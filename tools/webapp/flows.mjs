// The web app's main flows in one browser, against a fresh server (see run.sh).
//   node flows.mjs chrome|firefox|webkit <server> <shots dir> <the app on another origin> <docs/ as GitHub Pages serves it>
import { chromium, firefox, webkit } from 'playwright-core'
import { chmodSync, closeSync, ftruncateSync, mkdirSync, mkdtempSync, openSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createHash, randomBytes } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import { crc32, deflateRawSync } from 'node:zlib'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const [name, server, shots, elsewhere, pages] = process.argv.slice(2)
mkdirSync(shots, { recursive: true })
const APP = `${server}/app/`
const HOST = new URL(server).host
/** Sessions the server holds (run.sh's PLAINTEXT_DB for it). */
const sessions = () => +execFileSync('sqlite3', [process.env.SERVER_DB, 'SELECT count(*) FROM sessions']).toString()
/** Change the server's database behind its back, as its admin's tools would (plans, here). */
const sql = (q) => execFileSync('sqlite3', ['-cmd', '.timeout 5000', process.env.SERVER_DB, q])
/** The Stripe page run.sh gives the server as PLAINTEXT_CHECKOUT_URL. */
const CHECKOUT = 'https://buy.stripe.com/test_webapp'
/** Stripe's customer portal, run.sh's PLAINTEXT_STRIPE_PORTAL_URL. */
const PORTAL = 'https://billing.stripe.com/p/login/test_webapp'
const PASSWORD = 'correct horse battery staple'
/** The CLI run.sh builds, with a home of its own. */
const CLI = fileURLToPath(new URL('../../target/debug/plaintext', import.meta.url))
const cliHome = mkdtempSync(join(tmpdir(), 'plaintext-webapp-cli-'))
/** Sign alice in with the CLI and run `plaintext <args>` in the same terminal: it asks for her Secret Key and password
 *  only on a terminal, so this gives it one (a pty) and answers each prompt as it shows. */
const PTY = `import os, pty, sys
cli, server, sk, pw, *args = sys.argv[1:]
pid, fd = pty.fork()
if pid == 0:
    os.execv('/bin/sh', ['sh', '-c', '"$0" signin --server "$1" --username alice && shift && "$0" "$@"', cli, server, *args])
out, pos, answers = b'', 0, [(b'Secret Key', sk), (b'Password', pw)]
while True:
    try:
        chunk = os.read(fd, 1024)
    except OSError:
        break
    if not chunk:
        break
    out += chunk
    if answers and answers[0][0] in out[pos:]:
        pos = len(out)
        os.write(fd, answers.pop(0)[1].encode() + b'\\n')
status = os.waitpid(pid, 0)[1]
if os.waitstatus_to_exitcode(status):
    sys.exit(out.decode(errors='replace'))
`
const cliEnv = (more = {}) => ({ ...process.env, PLAINTEXT_HOME: cliHome, PLAINTEXT_KEYCHAIN: 'file', ...more })
const asAlice = (secretKey, password, ...args) => execFileSync('python3', ['-c', PTY, CLI, server, secretKey, password, ...args], { env: cliEnv(), stdio: 'pipe', timeout: 60_000 })
/** A zip of `files` ({name: bytes}), deflated, as 1Password writes a .1pux. */
function zip(files) {
  const parts = [], dir = []
  let at = 0
  for (const [name, data] of Object.entries(files)) {
    const n = Buffer.from(name), z = deflateRawSync(data), crc = crc32(data)
    const head = (sig, size) => {
      const h = Buffer.alloc(size)
      h.writeUInt32LE(sig, 0)
      return h
    }
    // Version 2.0, deflate, 1980-01-01, the sizes and the name; a central entry also says where its file starts.
    const l = head(0x04034b50, 30)
    l.writeUInt16LE(20, 4), l.writeUInt16LE(8, 8), l.writeUInt16LE(0x21, 12), l.writeUInt32LE(crc, 14), l.writeUInt32LE(z.length, 18), l.writeUInt32LE(data.length, 22), l.writeUInt16LE(n.length, 26)
    const c = head(0x02014b50, 46)
    c.writeUInt16LE(20, 4), c.writeUInt16LE(20, 6), c.writeUInt16LE(8, 10), c.writeUInt16LE(0x21, 14), c.writeUInt32LE(crc, 16), c.writeUInt32LE(z.length, 20), c.writeUInt32LE(data.length, 24), c.writeUInt16LE(n.length, 28), c.writeUInt32LE(at, 42)
    parts.push(l, n, z)
    dir.push(c, n)
    at += 30 + n.length + z.length
  }
  const cd = Buffer.concat(dir)
  const end = Buffer.alloc(22)
  end.writeUInt32LE(0x06054b50, 0), end.writeUInt16LE(dir.length / 2, 8), end.writeUInt16LE(dir.length / 2, 10), end.writeUInt32LE(cd.length, 12), end.writeUInt32LE(at, 16)
  return Buffer.concat([...parts, cd, end])
}
/** A real 1Password export (the client's test fixture): 7 items in Personal, an archived one in Shared, and a picture.
 *  Its card is linked to a login beside it and to the one in Shared. */
const EXPORT = JSON.parse(readFileSync(new URL('../../client/tests/fixtures/export.data', import.meta.url), 'utf8'))
EXPORT.accounts[0].vaults[0].items
  .find((i) => i.overview.title === 'Credit Card')
  .details.sections.push({ title: 'Related Items', fields: ['55qbj3r6ftglrawryv46obdotq', 'ntcwvemxscv73f5venaa2vqs44'].map((reference) => ({ title: 'Linked', value: { reference } })) })
const PUX = zip({
  'export.data': Buffer.from(JSON.stringify(EXPORT)),
  'files/oakiw7lqbp53fgqrxrk63su2gu__keepassxc.png': Buffer.from('\x89PNG not really a picture'),
})
let failures = 0
const log = (...a) => console.log(`[${name}]`, ...a)
function check(cond, what) {
  if (cond) log('ok  ', what)
  else {
    failures++
    log('FAIL', what)
  }
}

/** Chrome alone has DevTools' protocol (throttling, the heap, virtual authenticators), clipboard permissions and mobile emulation. */
const CHROME = name === 'chrome'
const browser = name === 'webkit' ? await webkit.launch() : name === 'firefox' ? await firefox.launch({ headless: !process.env.HEADFUL }) : await chromium.launch({ channel: 'chrome', headless: !process.env.HEADFUL })
const errors = []
async function newPage(ctx) {
  const page = await ctx.newPage()
  // WebKit's screenshots add a stylesheet of Playwright's own, which the CSP rightly refuses.
  page.on('console', (m) => m.type() === 'error' && !(name === 'webkit' && m.text().startsWith('Refused to apply a stylesheet')) && errors.push(m.text()))
  page.on('pageerror', (e) => errors.push(e.message))
  page.dialogs = [] // what each confirm() asked, all accepted
  page.on('dialog', (d) => (page.dialogs.push(d.message()), d.accept()))
  return page
}
const ctx = await browser.newContext({ viewport: { width: 1280, height: 820 }, locale: 'en-US', ...(CHROME && { permissions: ['clipboard-read', 'clipboard-write'] }) })
const page = await newPage(ctx)
/** How many elements are still alive (in the page or detached, after a garbage
 *  collection) that show `text` or a one-time code. Chrome only. */
async function liveElements(p, text) {
  const cdp = await p.context().newCDPSession(p)
  await cdp.send('HeapProfiler.collectGarbage')
  const { result } = await cdp.send('Runtime.evaluate', { expression: 'HTMLElement.prototype' })
  const { objects } = await cdp.send('Runtime.queryObjects', { prototypeObjectId: result.objectId })
  const { result: n } = await cdp.send('Runtime.callFunctionOn', {
    objectId: objects.objectId,
    functionDeclaration: 'function (t) { const m = this.filter((e) => { try { return e.classList.contains("otp") || e.textContent.includes(t) } catch { return false } }); /* prototypes throw */ return m.length }',
    arguments: [{ value: text }],
    returnByValue: true,
  })
  await cdp.detach()
  return n.value
}
/** A picture of a QR code drawn whole pixels to a module (CSSOM, which the CSP allows), so it reads back
 *  whatever it holds: at 220 px some codes' modules land between pixels. */
async function qrShot(qr, path) {
  await qr.evaluate((svg) => (svg.style.width = `${svg.viewBox.baseVal.width * 6}px`))
  await qr.screenshot({ path })
}
/** Stand in for the camera on `p`: getUserMedia gives a stream of the picture at `png`, drawn on a canvas. */
const camera = (p, png) =>
  p.evaluate((data) => {
    navigator.mediaDevices.getUserMedia = async () => {
      const img = new Image()
      img.src = `data:image/png;base64,${data}`
      await img.decode()
      const c = Object.assign(document.createElement('canvas'), { width: img.width + 80, height: img.height + 80 })
      const g = c.getContext('2d')
      const stream = c.captureStream(10)
      const draw = () => {
        if (!stream.active) return
        g.fillStyle = '#fff'
        g.fillRect(0, 0, c.width, c.height)
        g.drawImage(img, 40, 40)
        setTimeout(draw, 100)
      }
      draw()
      return stream
    }
  }, readFileSync(png).toString('base64'))
// No caret: hiding it injects a stylesheet, which the app's CSP refuses (and WebKit reports).
const shot = (p, file) => p.screenshot({ path: `${shots}/${file}.png`, caret: 'initial' })

try {
  // ---------- Signing up ----------
  await page.goto(APP)
  await page.getByRole('heading', { name: 'Welcome to Plaintext' }).waitFor()
  await shot(page, '01-welcome')
  await page.getByRole('button', { name: 'Create account' }).click()
  check(await page.getByText(`This server (${HOST})`).isVisible(), 'a self-hosted copy offers its own server')
  await page.getByRole('button', { name: 'Continue' }).click()
  await page.getByRole('heading', { name: 'Create your account' }).waitFor()
  check(await page.getByText('Nobody has an account on this server yet').isVisible(), 'the first account is told it becomes the admin')
  await page.getByLabel('Username', { exact: true }).fill('alice')
  // The generator: words for an account password, never a PIN.
  await page.getByRole('button', { name: 'Generate a password' }).click()
  const dialog = page.locator('dialog[open]')
  check((await dialog.getByRole('radio').count()) === 2, 'no PIN for an account password')
  const generated = await dialog.locator('output').textContent()
  check(generated.split('-').length >= 4, `the generator suggests words (${generated})`)
  await shot(page, '02-generator')
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await page.getByLabel('Password', { exact: true }).fill('short')
  await page.getByRole('button', { name: 'Create account' }).click()
  check(await page.getByText('too easy to guess').isVisible(), 'a weak password is refused')
  await page.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await page.getByRole('button', { name: 'Create account' }).click()

  // ---------- The Emergency Kit ----------
  await page.getByRole('heading', { name: 'Save your Emergency Kit' }).waitFor()
  const secretKey = (await page.locator('.secret-key').textContent()).trim()
  check(/^A1-/.test(secretKey), 'the kit shows the Secret Key')
  const done = page.getByRole('button', { name: 'I’ve saved it' })
  check(await done.isDisabled(), 'the kit must be saved before going on')
  await page.getByText('also in a login in your Account vault, with this kit attached').waitFor()
  await shot(page, '03-kit')
  if (!CHROME) await page.evaluate(() => (window.print = () => {}))
  await page.getByRole('button', { name: 'Print or save as PDF' }).click()
  check(await done.isEnabled(), 'printing the kit lets you go on')
  await done.click()

  // ---------- Items ----------
  await page.locator('.row').first().waitFor()
  check(await page.locator('.row', { hasText: `Plaintext (${HOST})` }).isVisible(), 'the account’s own login is in the vault')
  // One item is always selected beside the list (UI.md "Desktop selection"), and typing outside a field goes to the
  // search, which Escape clears (UI.md "Keyboard-first").
  await page.locator('.item h2').first().waitFor()
  check((await page.locator('.row.on').count()) === 1 && (await page.locator('.item h2').count()) === 1, 'one item is selected and shown beside the list')
  await page.locator('.row').first().focus()
  await page.keyboard.type('pl')
  check((await page.getByRole('searchbox').inputValue()) === 'pl' && (await page.getByRole('searchbox').evaluate((s) => s === document.activeElement)), 'typing in the list goes to the search')
  await page.keyboard.press('Escape')
  check((await page.getByRole('searchbox').inputValue()) === '', 'Escape clears the search')
  // Ctrl+? (⌘? on a Mac) lists the window's keys.
  await page.locator('.row').first().focus()
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+?' : 'Control+?')
  await page.getByRole('heading', { name: 'Keyboard Shortcuts' }).waitFor()
  await page.keyboard.press('Escape')
  // Getting started (UI.md): the import step, whose ✕ moves on to the browser step, whose ✕ dismisses the card.
  await page.locator('.setup', { hasText: 'Import your passwords' }).waitFor()
  await page.getByRole('button', { name: 'Dismiss Import your passwords' }).click()
  await page.locator('.setup', { hasText: 'Connect your browser' }).waitFor()
  await page.getByRole('button', { name: 'Dismiss Connect your browser' }).click()
  await page.locator('.setup').waitFor({ state: 'detached' })
  check(true, 'Getting started shows one step at a time until dismissed')
  await page.getByRole('button', { name: 'New item', exact: true }).click()
  await page.getByRole('heading', { name: 'New item' }).waitFor()
  const ed = page.locator('form.editor')
  const generatedItemPw = await ed.getByLabel('Password', { exact: true }).inputValue()
  check(generatedItemPw.length >= 16, 'a new login starts with a generated password')
  await ed.getByLabel('Title').fill('GitHub')
  await ed.getByLabel('Username', { exact: true }).fill('alice@example.com')
  await ed.getByLabel('Website 1').fill('https://github.com')
  // A new username from the generator, and the history of what was generated and used (UI.md "The generator").
  const storedValues = () => page.evaluate(() => new Promise((ok) => (indexedDB.open('plaintext').onsuccess = (e) => {
    const s = e.target.result.transaction('kv').objectStore('kv')
    s.getAllKeys().onsuccess = (k) => (s.getAll().onsuccess = (v) => (e.target.result.close(), ok(k.target.result.map((key, i) => [key, v.target.result[i]]).filter(([key]) => String(key).startsWith('generated:')))))
  })))
  await ed.getByRole('button', { name: 'Generate a username' }).click()
  const maker = page.locator('dialog[open]')
  const newName = (await maker.locator('output').textContent()).trim()
  check(/^[a-z]{6,18}\d\d$/.test(newName), `the generator makes a username (${newName})`)
  await shot(page, '03b-username')
  check(!(await storedValues()).length, 'what the generator only showed isn’t kept')
  await maker.getByRole('button', { name: 'Use', exact: true }).click()
  check((await ed.getByLabel('Username', { exact: true }).inputValue()) === newName, 'Use puts it in the editor')
  await ed.getByRole('button', { name: 'New password' }).click()
  const usedPw = await ed.getByLabel('Password', { exact: true }).inputValue()
  await ed.getByRole('button', { name: 'Generate a password' }).click()
  await page.locator('dialog[open]').getByRole('button', { name: 'Generator history' }).click()
  const historySheet = page.locator('dialog[open]').last()
  await historySheet.locator('.generated-list li').nth(1).waitFor()
  const historyRows = await historySheet.locator('.generated-list li').allTextContents()
  check(historyRows.length === 2 && historyRows.every((r) => r.includes('github.com')) && !historyRows.join().includes(usedPw) && historyRows[1].includes(newName), `the history lists what was used, with its site, passwords hidden (${JSON.stringify(historyRows)})`)
  await historySheet.getByRole('button', { name: 'Show password' }).click()
  check((await historySheet.locator('.generated-list li').first().textContent()).includes(usedPw), 'and shows a password when asked')
  await shot(page, '03c-history')
  const storedHistory = JSON.stringify(await storedValues())
  check(storedHistory.length > 100 && !storedHistory.includes(usedPw) && !storedHistory.includes(newName), 'the history is stored sealed')
  await historySheet.getByRole('button', { name: 'Clear history' }).click()
  await page.locator('dialog[open]').last().getByRole('button', { name: 'Clear history' }).click()
  await historySheet.getByText('Nothing here yet', { exact: false }).waitFor()
  check(!(await storedValues()).length, 'Clear history deletes it from the storage too')
  await historySheet.getByRole('button', { name: 'Done' }).click()
  await page.locator('dialog[open]').getByRole('button', { name: 'Cancel' }).click()
  await ed.getByLabel('Username', { exact: true }).fill('alice@example.com')
  await ed.getByLabel('One-time code').fill('GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ')
  await shot(page, '04-editor')
  await page.getByRole('button', { name: 'Save' }).click()
  await page.locator('.item h2', { hasText: 'GitHub' }).waitFor()
  check(/^\d{3} \d{3}$/.test((await page.locator('.otp').textContent()).trim()), 'the one-time code shows')
  await shot(page, '05-detail')

  // A card from its template.
  await page.getByRole('button', { name: /New item/ }).first().click()
  await ed.locator('select').first().selectOption('card')
  await ed.getByLabel('Title').fill('Visa')
  const number = ed.getByRole('textbox', { name: 'Number', exact: true })
  const type = ed.getByRole('textbox', { name: 'Type', exact: true })
  await number.fill('5555 5555 5555 4444')
  check((await type.inputValue()) === 'Mastercard', 'a card’s number fills in its type')
  await number.fill('4111 1111 1111 1234')
  check((await type.inputValue()) === 'Visa', 'which goes on following the number')
  // Its billing address, in the separate fields a checkout asks for.
  const address = (name) => ed.getByRole('textbox', { name, exact: true })
  await address('Street address').fill('1 Main St')
  await address('Country').fill('USA')
  const parts = await ed.locator('.section-edit').last().locator('.label-input').evaluateAll((all) => all.map((i) => i.value))
  check(parts.join() === 'Street address,Apartment,City,State,Postal code,Country', `a card’s address is in separate fields (${parts})`)
  await shot(page, '05-card-address')
  // Another one is six fields too, and the typing goes on in its street.
  await ed.getByLabel('Type of the new field').selectOption('address')
  await ed.getByRole('button', { name: 'Add field' }).click()
  await page.keyboard.type('2 Work Rd')
  const another = ed.locator('.section-edit').last()
  check((await another.locator('.field-edit').count()) === 6 && (await another.getByRole('textbox', { name: 'Street address', exact: true }).inputValue()) === '2 Work Rd', 'Add field, Address adds another')
  // Off again whole, which asks first as something was typed there; an empty one goes at once, and one left with a name but
  // no fields isn't kept.
  const count = await ed.locator('.section-edit').count()
  page.dialogs.length = 0
  await another.getByRole('button', { name: 'Remove section', exact: true }).click()
  await ed.getByRole('button', { name: 'Add section' }).click()
  await page.keyboard.type('Nothing here')
  await another.getByRole('button', { name: 'Remove section', exact: true }).click()
  check(page.dialogs.length === 1 && page.dialogs[0].startsWith('Remove this section?') && (await ed.locator('.section-edit').count()) === count - 1, `Remove section takes one off, asking only when something is in it (${page.dialogs})`)
  await ed.getByRole('button', { name: 'Add section' }).click()
  await page.keyboard.type('Left empty')
  await another.getByRole('button', { name: 'Remove Text', exact: true }).click()
  // Its notes hidden until revealed (UI.md "Item detail").
  await ed.getByLabel('Notes', { exact: true }).fill('Bank hotline 0800 555 0199')
  await ed.getByLabel('Hide notes until revealed').check()
  await page.getByRole('button', { name: 'Save' }).click()
  await page.locator('.row', { hasText: 'Visa •••• 1234' }).waitFor()
  check(true, 'a card shows its network and last four digits')
  // Its number is hidden on its page until revealed, and in sight in the editor (UI.md "Item detail").
  const row = page.locator('.item .field-view', { hasText: 'Number' }).first()
  const digits = async () => (await row.innerText()).replace(/\D/g, '')
  const hidden = await digits()
  await row.getByRole('button', { name: 'Show number', exact: true }).click()
  check(hidden === '' && (await digits()).endsWith('1234'), 'a card’s number is hidden on its page until it’s revealed')
  // A field named as it's added and renamed later, and dates in the browser's format (DESIGN "Field names and dates").
  await page.getByRole('button', { name: 'Edit', exact: true }).click()
  check((await ed.getByRole('textbox', { name: 'Number', exact: true }).getAttribute('type')) === 'text', 'and in sight in the editor')
  const titles = await ed.getByLabel('Section name', { exact: true }).evaluateAll((all) => all.map((i) => i.value))
  check(titles.length === count - 1 && !titles.includes('Left empty') && !titles.includes('Nothing here'), `a removed section and one without fields are gone after a save (${titles})`)
  const until = ed.getByLabel('Expiry date', { exact: true })
  // Firefox and Safari have no picker for a month: text, in the browser's format.
  const months = (await until.getAttribute('type')) === 'month' && (await until.evaluate((i) => i.type)) === 'month'
  check(months === CHROME && (months || (await until.getAttribute('placeholder')) === 'MM/YYYY'), `a card’s expiry is typed as the browser writes months (${months}, ${await until.getAttribute('placeholder')})`)
  await until.fill(months ? '2031-07' : '7/31')
  // One nobody can read is kept as it was typed.
  if (!months) await ed.getByLabel('Valid from', { exact: true }).fill('last May')
  for (const [type, name, value] of [['text', 'Sort code', '12-34-56'], ['date', 'Opened', '2027-12-05'], ['otp', 'Bank code', 'otpauth://totp/x?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&period=60'], ['otp', 'Card code', 'GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ'], ['otp', 'Broken code', 'not base32!'], ['sign_in', 'Way in', 'apple']]) {
    await ed.getByLabel('Type of the new field').selectOption(type)
    await ed.getByRole('button', { name: 'Add field' }).click()
    await page.keyboard.type(name) // over the type's name, which is selected
    await ed.locator('.field-edit').last().locator('input').last().fill(value)
  }
  check((await ed.locator('.field-edit').last().locator('input').last().evaluate((i) => [...i.list.options].map((o) => o.value).slice(0, 3).join())) === 'Google,Apple,GitHub', 'Sign in with offers the well-known providers')
  await page.getByRole('button', { name: 'Save' }).click()
  const shown = async () => (await page.locator('.item .field-view').allInnerTexts()).map((x) => x.replace(/\s+/g, ' ').trim())
  await page.locator('.item .field-view', { hasText: 'Sort code' }).first().waitFor()
  const rows = await shown()
  check(['Sort code 12-34-56', 'Expiry date 07/2031', 'Opened 12/05/2027', 'Way in Apple', ...(months ? [] : ['Valid from last May'])].every((r) => rows.some((x) => x.startsWith(r))), `a field shows by the name it was given, and dates as the browser writes them (${rows.join(' | ')})`)
  // One-time codes in a section show the current code, each counting down by itself, never the setup (UI.md "Item detail").
  const codeRow = page.locator('.item .field-view', { hasText: 'Bank code' })
  const broken = rows.find((x) => x.startsWith('Broken code'))
  const secs = (await page.locator('.item .otp-left').allTextContents()).map((x) => parseInt(x))
  const off = secs.map((s, i) => (s + Math.floor(Date.now() / 1000)) % [60, 30][i])
  check(secs.length === 2 && off.every((s) => s <= 3), `each counts down in its own period (${secs}, off by ${off})`)
  await page.waitForFunction((was) => [...document.querySelectorAll('.item .otp-left')].every((e, i) => parseInt(e.textContent) !== was[i]), secs)
  check(/^\d{3} \d{3}$/.test((await codeRow.locator('.otp').textContent()).trim()) && (await codeRow.getByRole('button', { name: 'Copy bank code' }).isVisible()) && broken === 'Broken code This one-time code setting isn’t valid.' && !(await page.locator('.item').innerText()).includes('base32'), `a one-time code in a section shows its code, and says when its setup isn’t valid (${broken})`)
  await shot(page, '05-section-codes')
  await page.getByRole('button', { name: 'Edit', exact: true }).click()
  check((await ed.getByLabel('Opened', { exact: true }).inputValue()) === '2027-12-05', 'a date is kept in one form')
  await ed.locator('.label-input').evaluateAll((all) => (all.find((i) => i.value === 'Opened').dataset.t = '1'))
  await ed.locator('.label-input[data-t]').fill('Member since')
  await page.getByRole('button', { name: 'Save' }).click()
  await page.locator('.item .field-view', { hasText: 'Member since' }).first().waitFor()
  check((await shown()).some((x) => x.startsWith('Member since 12/05/2027')), 'a field is renamed, and keeps its value')
  // The addresses in Identity items are offered where a username is typed.
  await page.getByRole('button', { name: /New item/ }).first().click()
  await ed.locator('select').first().selectOption('identity')
  await ed.getByLabel('Title').fill('Me')
  await ed.getByRole('textbox', { name: 'Email', exact: true }).fill('me@example.org')
  await page.getByRole('button', { name: 'Save' }).click()
  await page.locator('.item h2', { hasText: 'Me' }).waitFor()
  await page.getByRole('button', { name: /New item/ }).first().click()
  await ed.getByRole('button', { name: 'Generate a username' }).click()
  await page.locator('dialog[open]').getByRole('button', { name: 'me@example.org' }).click()
  check((await ed.getByLabel('Username', { exact: true }).inputValue()) === 'me@example.org', 'an Identity item’s address is offered as a username')
  await page.getByRole('button', { name: 'Cancel' }).click()
  await page.locator('form.editor').waitFor({ state: 'detached' })
  await page.locator('.row', { hasText: 'Visa' }).click()
  await page.locator('.item h2', { hasText: 'Visa' }).waitFor()
  const item = page.locator('.item')
  check(!(await item.getByText('0800 555 0199').count()), 'hidden notes show as dots')
  await item.getByRole('button', { name: 'Show notes' }).click()
  check(await item.getByText('Bank hotline 0800 555 0199').isVisible(), 'Show reveals hidden notes')
  await item.getByRole('button', { name: 'Hide notes' }).click()
  check(!(await item.getByText('0800 555 0199').count()), 'and Hide hides them again')

  // ---------- Locations and Nearby (UI.md "Home") ----------
  const nearby = page.getByRole('button', { name: 'Nearby', exact: true })
  check(!(await nearby.count()), 'without a location on any item there’s no Nearby')
  await ctx.grantPermissions([...(CHROME ? ['clipboard-read', 'clipboard-write'] : []), 'geolocation'])
  await ctx.setGeolocation({ latitude: 52.5219, longitude: 13.4132, accuracy: 10 })
  await page.getByRole('button', { name: /New item/ }).first().click()
  await ed.locator('select').first().selectOption('note')
  await ed.getByLabel('Title').fill('Gym locker')
  await ed.getByLabel('Type of the new field').selectOption('location')
  await ed.getByRole('button', { name: 'Add field' }).click()
  const place = ed.getByRole('textbox', { name: 'Location', exact: true })
  await place.fill('Alexanderplatz 1, Berlin')
  check(await ed.getByText('An address alone doesn’t show in Nearby').isVisible(), 'an address alone says it isn’t enough for Nearby')
  await ed.getByRole('button', { name: 'Use my current location' }).click()
  await page.waitForFunction(() => /\(52\.52190, 13\.41320\)$/.test(document.querySelector('form.editor [aria-label="Location"]').value))
  check((await place.inputValue()) === 'Alexanderplatz 1, Berlin (52.52190, 13.41320)', 'the current location goes after the address')
  await shot(page, '05-location-edit')
  await page.getByRole('button', { name: 'Save' }).click()
  await page.locator('.item h2', { hasText: 'Gym locker' }).waitFor()
  check((await item.getByRole('link', { name: 'Open on OpenStreetMap' }).getAttribute('href')) === 'https://www.openstreetmap.org/?mlat=52.52190&mlon=13.41320#map=17/52.52190/13.41320', 'a location opens on a map only by its link')
  await ctx.setGeolocation({ latitude: 52.523, longitude: 13.414, accuracy: 10 })
  await nearby.click()
  await page.locator('.row', { hasText: 'Gym locker' }).getByText('134 m').waitFor()
  check((await page.locator('.row').count()) === 1, 'Nearby lists the item saved there, with how far it is')
  await shot(page, '05-nearby')
  await ctx.setGeolocation({ latitude: 48.8584, longitude: 2.2945, accuracy: 10 })
  await page.getByRole('button', { name: 'Look again' }).click()
  await page.getByText('Nothing nearby').waitFor()
  check(!(await page.locator('.row').count()), 'and not from somewhere else')
  await ctx.setGeolocation({ latitude: 52.54, longitude: 13.414, accuracy: 3000 })
  await page.getByRole('button', { name: 'Look again' }).click()
  await page.getByText('only to within 3 km').waitFor()
  check(await page.locator('.row', { hasText: 'Gym locker' }).isVisible(), 'a rough position lists what may be near, and says so')
  // Refused, as the browser says it once somebody blocks the page.
  await page.evaluate(() => Object.defineProperty(navigator.geolocation, 'getCurrentPosition', { configurable: true, value: (_, no) => no({ code: 1 }) }))
  await page.getByRole('button', { name: 'Look again' }).click()
  await page.getByText('Plaintext can’t see where you are').waitFor()
  check(await page.getByText('Allow location for this page in your browser').isVisible(), 'refused, Nearby says how to allow it')
  await shot(page, '05-nearby-refused')
  await page.evaluate(() => delete navigator.geolocation.getCurrentPosition)
  await page.getByRole('button', { name: 'All items' }).click()
  await page.locator('.row', { hasText: 'Gym locker' }).click()
  await page.locator('.item h2', { hasText: 'Gym locker' }).waitFor()
  await page.getByRole('button', { name: 'Delete', exact: true }).click()
  await page.locator('.row', { hasText: 'Gym locker' }).waitFor({ state: 'detached' })
  check(!(await nearby.count()), 'Nearby goes with the last location')
  await page.locator('.row', { hasText: 'Visa' }).click()
  await page.locator('.item h2', { hasText: 'Visa' }).waitFor()

  // ---------- Related items and item links (UI.md "Item detail") ----------
  await item.getByRole('button', { name: 'Add related item' }).click()
  const picker = page.locator('dialog[open]')
  await picker.getByRole('button', { name: 'GitHub' }).waitFor()
  check(!(await picker.getByRole('button', { name: 'Visa' }).count()), 'an item isn’t offered as its own related one')
  await picker.getByRole('searchbox').fill('git')
  await picker.getByRole('button', { name: 'Me' }).waitFor({ state: 'detached' })
  await shot(page, '05-related-pick')
  await picker.getByRole('button', { name: 'GitHub' }).click()
  await item.locator('.related .target', { hasText: 'GitHub' }).waitFor()
  await shot(page, '05-related')
  await item.locator('.related .target', { hasText: 'GitHub' }).click()
  await page.locator('.item h2', { hasText: 'GitHub' }).waitFor()
  check(await item.locator('.related .target', { hasText: 'Visa' }).isVisible(), 'a related item opens on a press, and links back')
  const toast = page.getByText('It opens this item only for people who already have its vault.')
  await item.getByRole('button', { name: 'Copy item link' }).click()
  await toast.waitFor()
  const itemLink = CHROME ? await page.evaluate(() => navigator.clipboard.readText()) : await page.evaluate(() => `${location.origin}${location.pathname}#item/${JSON.parse(localStorage.getItem('home:lastItem')).vault}/${JSON.parse(localStorage.getItem('home:lastItem')).id}`)
  check(new RegExp(`^${APP}#item/[0-9a-f]{32}/[0-9a-f]{32}$`).test(itemLink), 'an item link holds two ids and nothing else')
  // Opened in this tab, from an address or pasted into the search (an app's link too), it shows the item and stays out
  // of the address; anything else says so.
  const opened = async (go, title, what) => {
    await page.locator('.row', { hasText: title === 'Visa' ? 'GitHub' : 'Visa' }).first().click()
    await page.locator('.item h2', { hasText: title === 'Visa' ? 'GitHub' : 'Visa' }).waitFor()
    await go()
    await page.locator('.item h2', { hasText: title }).waitFor()
    check(!(await page.evaluate(() => location.hash)) && !(await page.locator('dialog[open]').count()), what)
  }
  await opened(() => page.evaluate((l) => (location.href = l), itemLink), 'GitHub', 'an item link opens its item, and leaves the address')
  await opened(() => page.getByRole('searchbox').fill(itemLink.replace(/^.*#item\//, 'plaintext://item/')), 'GitHub', 'an app’s item link pasted into the search opens it too')
  check(!(await item.getByText('hunter2').count()) && (await page.getByRole('searchbox').inputValue()) === '', 'it only shows the item')
  for (const [bad, said] of [[`${itemLink}?copy=password`, 'That isn’t a link to an item in Plaintext.'], [itemLink.slice(0, -40), 'That isn’t a link to an item in Plaintext.'], [`${itemLink.slice(0, -32)}${'0'.repeat(32)}`, 'That link’s item isn’t in your vaults here.']]) {
    await page.evaluate((l) => (location.href = l), bad)
    await page.getByText(said).waitFor()
    check(await page.locator('.item h2', { hasText: 'GitHub' }).isVisible(), `a bad link says so and changes nothing (${said})`)
  }
  // Taken off from the other end.
  await item.getByRole('button', { name: 'Remove Visa from related items' }).click()
  await item.locator('.related').waitFor({ state: 'detached' })
  await page.locator('.row', { hasText: 'Visa' }).click()
  await page.locator('.item h2', { hasText: 'Visa' }).waitFor()
  check(!(await item.locator('.related').count()), 'taken off at one end, a related item is gone at both')

  // ---------- The sidebar (UI.md "Desktop sidebar") ----------
  const nav = (name) => page.locator('.side .nav', { hasText: name })
  await nav('Categories').waitFor()
  check(!(await nav('Logins').isVisible()), 'the kinds are closed under Categories at first')
  await nav('Categories').click()
  await nav('Payment Cards').waitFor()
  check((await nav('Logins').count()) === 1 && (await nav('Categories').getAttribute('aria-expanded')) === 'true', 'Categories opens a row for each kind the vaults hold')
  await nav('Favorites').click()
  await page.getByRole('heading', { name: 'No favorites yet' }).waitFor()
  check(!(await page.locator('.detail').isVisible()), 'an empty list takes the item’s place too')
  await nav('Payment Cards').click()
  await page.waitForFunction(() => document.querySelectorAll('.list .row').length === 1 && document.querySelector('.list .row.on')?.textContent.includes('Visa'))
  check(true, 'a kind’s row lists that kind, its first item selected')
  // A tag, renamed and then taken off every item that has it (UI.md "Desktop sidebar").
  await page.getByRole('button', { name: 'Edit', exact: true }).click()
  await ed.getByLabel('Tags').fill('money')
  await page.getByRole('button', { name: 'Save' }).click()
  await nav('money').click()
  await page.locator('.vault-bar', { hasText: 'money' }).waitFor()
  await page.getByRole('button', { name: 'Rename tag' }).click()
  await page.locator('dialog[open]').getByLabel('Name').fill('cards')
  await page.locator('dialog[open]').getByRole('button', { name: 'Rename' }).click()
  await page.locator('.vault-bar', { hasText: 'cards' }).waitFor()
  await page.locator('.item .tag', { hasText: 'cards' }).waitFor()
  check(!(await nav('money').count()), 'renaming a tag renames it on its items')
  await page.getByRole('button', { name: 'Remove tag' }).click()
  await page.locator('.side .group-label', { hasText: 'Tags' }).waitFor({ state: 'detached' })
  check(await nav('All items').evaluate((n) => n.classList.contains('on')), 'removing the last tag goes back to All items')
  // Sort by recently changed (Settings): the card, changed last, comes first.
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  await page.getByLabel('Sort by recently changed').check()
  await nav('All items').click()
  await page.waitForFunction(() => document.querySelector('.list .row')?.textContent.includes('Visa'))
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  await page.getByLabel('Sort by recently changed').uncheck()
  await nav('All items').click()
  check(true, 'Sort by recently changed puts the last change first')
  // How new logins fill (Settings): on their own subdomain only, until it's turned off there; and no choice of locking only
  // with the device, which the page hears of only with Lock when you lock the screen on.
  const startsOn = async (on) => {
    await page.getByRole('button', { name: /New item/ }).first().click()
    const box = ed.getByLabel('Fill only on this subdomain')
    const ok = (await box.isChecked()) === on && (await ed.getByText('A login for app.example.com fills there').isVisible())
    if (on) await shot(page, '05-subdomain')
    await page.getByRole('button', { name: 'Cancel' }).click()
    await page.locator('form.editor').waitFor({ state: 'detached' })
    return ok
  }
  const newExact = async (on) => {
    await page.getByRole('button', { name: 'Settings', exact: true }).click()
    await page.getByLabel('New logins fill only on their subdomain').setChecked(on)
    await page.getByText('Saved.').first().waitFor()
    if (!on) check(!(await page.locator('.settings option', { hasText: 'When this device locks' }).count()), 'Settings offers no lock the page can’t hear of'), await shot(page, '05-settings')
    await nav('All items').click()
  }
  check(await startsOn(true), 'a new login starts on its own subdomain only, and says what that means')
  await newExact(false)
  check(await startsOn(false), 'turned off in Settings, a new login starts on its whole site')
  await newExact(true)
  // The list's edge drags, and the width is remembered (UI.md "List width").
  const paneWidth = () => page.locator('.pane').evaluate((p) => Math.round(p.getBoundingClientRect().width))
  const narrow = await paneWidth()
  const edge = await page.locator('.list-edge').boundingBox()
  await page.mouse.move(edge.x + 4, edge.y + 200)
  await page.mouse.down()
  await page.mouse.move(edge.x + 104, edge.y + 200, { steps: 4 })
  await page.mouse.up()
  const dragged = await paneWidth()
  check(Math.abs(dragged - narrow - 100) <= 2 && (await page.evaluate(() => +localStorage.getItem('home:listWidth'))) === dragged, 'the list’s edge drags, and its width is kept')
  // Sync now, from the main menu.
  await page.getByRole('button', { name: 'Main menu' }).click()
  await page.getByRole('menuitem', { name: 'Sync now' }).click()
  await page.locator('.sync-line:empty').waitFor({ state: 'attached' })
  check(!(await page.locator('.banner p').count()), 'Sync now syncs, with nothing to report')

  // ---------- Attachments (UI.md "Item detail") ----------
  const files = `${shots}/files`
  mkdirSync(files, { recursive: true })
  /** Download an attachment from its row: the file's bytes, as the browser saved them. */
  const fetched = async (p, file) => {
    const [d] = await Promise.all([p.waitForEvent('download'), p.locator('.files:not(.saves) li', { hasText: file }).getByRole('button', { name: `Download ${file}` }).click()])
    const to = `${files}/got-${d.suggestedFilename()}`
    await d.saveAs(to)
    return readFileSync(to)
  }
  await page.locator('.item h2', { hasText: 'Visa' }).waitFor()
  writeFileSync(`${files}/receipt.txt`, 'paid in full')
  const [chooser] = await Promise.all([page.waitForEvent('filechooser'), page.getByRole('button', { name: 'Add attachment' }).click()])
  await chooser.setFiles(`${files}/receipt.txt`)
  await page.getByText('Attached receipt.txt.').waitFor()
  check(await page.getByRole('button', { name: 'Add attachment' }).evaluate((b) => b === document.activeElement), 'the focus stays on Add attachment after the page redraws')
  const pick = page.locator('.item input[type=file]')
  check((await fetched(page, 'receipt.txt')).toString() === 'paid in full', 'an attachment goes up and comes back as it was')
  // Exactly the 64 MB limit, from disk (Playwright caps files it passes from memory), then a byte over it.
  const MAX = (64 << 20) - 41
  const big = randomBytes(MAX)
  writeFileSync(`${files}/big.bin`, big)
  await pick.setInputFiles(`${files}/big.bin`)
  // The list, not the message: on a busy machine that is gone after its 4 s before this looks.
  await page.locator('.files:not(.saves) li', { hasText: 'big.bin' }).getByRole('button', { name: 'Remove big.bin' }).waitFor({ timeout: 300_000 })
  const back = await fetched(page, 'big.bin')
  const sha256 = (b) => createHash('sha256').update(b).digest('hex')
  check(back.length === MAX && sha256(back) === sha256(big), 'a 64 MB attachment goes up and comes back whole')
  const fd = openSync(`${files}/huge.bin`, 'w')
  ftruncateSync(fd, MAX + 1)
  closeSync(fd)
  await pick.setInputFiles(`${files}/huge.bin`)
  await page.getByText('huge.bin is too big: attachments can be up to 64 MB.').waitFor()
  check(!(await page.locator('.files:not(.saves) li', { hasText: 'huge.bin' }).count()), 'a file over 64 MB is refused before it’s read')
  await page.locator('.files:not(.saves) li', { hasText: 'big.bin' }).getByRole('button', { name: 'Remove big.bin' }).click()
  await page.locator('.files:not(.saves) li', { hasText: 'big.bin' }).waitFor({ state: 'detached' })
  check(page.dialogs.at(-1)?.startsWith('Remove big.bin?') && (await page.locator('.files:not(.saves) li').count()) === 1, 'an attachment comes off after asking')
  await shot(page, '05-attachments')
  // Locking cuts an upload off: unlocking doesn't wait for it, and nothing after the lock names the file.
  // Chrome's uplink slowed to 1 MB/s, so the lock surely comes mid-upload (WebKit has no throttling).
  const cdp = CHROME && (await ctx.newCDPSession(page))
  if (cdp) await cdp.send('Network.emulateNetworkConditions', { offline: false, latency: 0, downloadThroughput: -1, uploadThroughput: 1 << 20 })
  // Lock is pressed from inside the page as the upload starts: a click from here can wait past its 30 s on a busy machine
  // once the 64 MB go out.
  await page.evaluate((ms) => {
    const send = window.fetch
    window.fetch = (...a) => {
      if (String(a[0]?.url ?? a[0]).includes('/files/')) {
        window.fetch = send
        setTimeout(() => [...document.querySelectorAll('.side-foot button')].find((b) => b.textContent === 'Lock').click(), ms)
      }
      return send(...a)
    }
  }, cdp ? 1000 : 0)
  await pick.setInputFiles(`${files}/big.bin`)
  await page.getByLabel('Password', { exact: true }).fill(PASSWORD, { timeout: 300_000 })
  const unlockedAt = Date.now()
  await page.getByRole('button', { name: 'Unlock' }).click()
  await page.locator('.row').first().waitFor()
  const took = Date.now() - unlockedAt
  const said = await page.locator('#toast').textContent()
  check(took < 20_000 && !said.includes('big.bin'), `locking mid-upload neither holds up the unlock nor names the file after (${took} ms, “${said}”)`)
  if (cdp) {
    await cdp.send('Network.emulateNetworkConditions', { offline: false, latency: 0, downloadThroughput: -1, uploadThroughput: -1 })
    await cdp.detach()
  }
  await page.locator('.row', { hasText: 'Visa' }).click()
  await page.locator('.files:not(.saves) li', { hasText: 'receipt.txt' }).waitFor()
  if (cdp) check(!(await page.locator('.files:not(.saves) li', { hasText: 'big.bin' }).count()), 'an upload the lock cut off isn’t attached')
  // On a fast machine it may have gone up before the lock.
  if (await page.locator('.files:not(.saves) li', { hasText: 'big.bin' }).count()) {
    await page.getByRole('button', { name: 'Remove big.bin' }).click()
    await page.locator('.files:not(.saves) li', { hasText: 'big.bin' }).waitFor({ state: 'detached' })
  }
  // The kit's PDF, attached to the account's own login at signup.
  await page.locator('.row', { hasText: `Plaintext (${HOST})` }).click()
  const pdf = (await fetched(page, 'Plaintext Emergency Kit - alice.pdf')).toString('latin1')
  check(pdf.startsWith('%PDF-') && pdf.includes(`(${secretKey}) Tj`), 'the account’s login has the Emergency Kit’s PDF attached')

  // Search, then edit, favorite, delete and undo, then delete for good.
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+f' : 'Control+f')
  await page.keyboard.type('git')
  await page.waitForFunction(() => document.querySelectorAll('.row').length === 1)
  check(true, 'search narrows the list')
  await page.locator('.row', { hasText: 'GitHub' }).click()
  await page.getByRole('button', { name: 'Edit', exact: true }).click()
  await ed.getByLabel('Title').fill('GitHub work')
  await page.getByRole('button', { name: 'Save' }).click()
  await page.locator('.item h2', { hasText: 'GitHub work' }).waitFor()
  await page.getByRole('button', { name: 'Favorite', exact: true }).click()
  await page.getByRole('button', { name: 'Unfavorite' }).waitFor()
  // Archived, it leaves the list but stays editable.
  await page.locator('.item-actions').getByRole('button', { name: 'Archive', exact: true }).click()
  await page.getByRole('button', { name: 'Unarchive' }).click()
  await page.locator('.item-actions').getByRole('button', { name: 'Archive', exact: true }).waitFor()
  check(true, 'an item you archived can be brought back from its page')
  await page.getByRole('button', { name: 'Delete', exact: true }).click()
  await page.getByRole('button', { name: 'Undo' }).click()
  await page.locator('.row', { hasText: 'GitHub work' }).waitFor()
  check(true, 'undo brings a deleted item back')
  await page.locator('.row', { hasText: 'GitHub work' }).click()
  await page.getByRole('button', { name: 'Delete', exact: true }).click()
  await page.getByRole('button', { name: 'Recently Deleted' }).click()
  await page.locator('.row', { hasText: 'GitHub work' }).click()
  await page.getByRole('button', { name: 'Delete for good' }).waitFor()
  check(!(await page.getByRole('button', { name: 'Add attachment' }).count()), 'nothing can be attached to a deleted item')
  await page.getByRole('button', { name: 'Delete for good' }).click()
  await page.locator('.detail').getByText('Nothing in this list matches “git”.').waitFor()
  check(!(await page.locator('.detail').getByRole('button', { name: 'New item' }).count()), 'Recently Deleted deletes for good, and its search miss offers no New item')
  await page.getByRole('button', { name: 'All items' }).click()
  // In All items a search that finds nothing offers New item, which starts one with the search as its title.
  await page.locator('.detail').getByRole('button', { name: 'New item' }).click()
  check((await ed.getByLabel('Title').inputValue()) === 'git', 'New item starts with the search as its title')
  await page.getByRole('button', { name: 'Cancel' }).click()
  await page.getByRole('button', { name: 'All items' }).click()
  await page.getByRole('searchbox').fill('')

  // The account is the heading over its vaults, New vault and People, and opens its settings.
  const group = page.getByRole('group', { name: `alice on ${HOST}` })
  check((await group.getByRole('button').allTextContents()).map((x) => x.replace(/\d+$/, '')).join('|') === `alice ${HOST.replace(/\d+$/, '')}|Personal|Account|New vault|People`, 'the sidebar has the account over its vaults, New vault and People')
  await group.getByRole('button', { name: `alice ${HOST}` }).click()
  await group.locator('.account[aria-current=page]').waitFor()
  check((await group.locator('[aria-current=page]').count()) === 1 && (await page.getByRole('button', { name: 'Settings', exact: true }).getAttribute('aria-current')) === null, 'its heading is the page that’s open')
  // The admin's account has no plan, so its page says nothing about plans.
  await page.locator('.settings[data-plans]').waitFor()
  check(!(await page.getByText('Plan:').count()) && !(await page.getByRole('link', { name: /Subscribe/ }).count()), 'an account without a plan shows nothing about plans')
  await page.getByRole('button', { name: 'Back to Settings' }).click()
  check((await page.locator('.detail').evaluate((d) => d.getBoundingClientRect().width)) > 900, 'Settings takes the width beside the side menu')
  await shot(page, '05-settings')
  await page.getByRole('button', { name: 'All items' }).click()

  // ---------- Watchtower (UI.md "Watchtower") ----------
  // Two logins sharing a weak password, one on plain http://.
  for (const [title, site] of [['Forum', 'https://forum.example'], ['Shop', 'http://shop.example']]) {
    await page.getByRole('button', { name: /New item/ }).first().click()
    await ed.getByLabel('Title').fill(title)
    await ed.getByLabel('Password', { exact: true }).fill('hunter2')
    await ed.getByLabel('Website 1').fill(site)
    await page.getByRole('button', { name: 'Save' }).click()
    await page.locator('.item h2', { hasText: title }).waitFor()
  }
  // Have I Been Pwned, stubbed: it has seen hunter2 42 times. Down at first, to show the check failing.
  const sha = createHash('sha1').update('hunter2').digest('hex').toUpperCase()
  const asked = []
  const leaked = []
  let hibpUp = false
  let hold = null // a promise each request waits on before it's answered
  await page.route('https://api.pwnedpasswords.com/**', async (r) => {
    asked.push(r.request().url())
    const h = await r.request().allHeaders()
    for (const k of ['referer', 'cookie', 'authorization', 'content-type']) if (h[k]) leaked.push(k)
    await hold
    const headers = { 'access-control-allow-origin': '*' }
    await r.fulfill(hibpUp ? { status: 200, headers, body: `0018A45C4D1DEF81644B54AB7F969B88D65:1\r\n${sha.slice(5)}:42\r\n` } : { status: 503, headers, body: '' }).catch(() => {}) // one the app stopped
  })
  // Its list of breached sites, whole: one site this password was set before the breach of, and one after.
  const sitesAsked = []
  let sitesUp = true
  const breachDay = (days) => new Date(Date.now() + days * 86_400_000).toISOString().slice(0, 10)
  const breach = (Name, Domain, BreachDate) => ({ Name, Title: Name, Domain, BreachDate, AddedDate: `${BreachDate}T00:00:00Z`, DataClasses: ['Email addresses', 'Passwords'], IsVerified: true })
  await page.route('https://haveibeenpwned.com/**', async (r) => {
    sitesAsked.push(r.request().url())
    const h = await r.request().allHeaders()
    for (const k of ['referer', 'cookie', 'authorization', 'content-type']) if (h[k]) leaked.push(k)
    if (!sitesUp) return r.fulfill({ status: 503, headers: { 'access-control-allow-origin': '*' }, body: '' })
    await r.fulfill({ status: 200, headers: { 'access-control-allow-origin': '*' }, json: [breach('Shop', 'shop.example', breachDay(2)), breach('Forum', 'forum.example', breachDay(-30))] }).catch(() => {})
  })
  await page.getByRole('button', { name: 'Watchtower' }).click()
  await page.getByRole('heading', { name: 'Watchtower' }).waitFor()
  const stat = async (label) => (await page.locator('.stats li', { has: page.locator('span', { hasText: new RegExp(`^${label}$`) }) }).locator('strong').textContent()).trim()
  check((await stat('Weak')) === '2' && (await stat('Reused')) === '2' && (await stat('Breached')) === '–', 'Watchtower counts the weak and reused passwords, and no breaches before the check is on')
  check(+(await stat('Unsecured')) >= 1 && (await page.locator('.watch-group', { hasText: 'Unsecured websites' }).locator('.title', { hasText: 'Shop' }).isVisible()), 'a login on plain http:// is unsecured')
  check(await page.locator('.watch-group', { hasText: 'Reused passwords' }).getByText('Used in 1 other item').first().isVisible(), 'a reused password says how many other items share it')
  check(!asked.length && !sitesAsked.length && (await stat('Breached sites')) === '–', 'nothing goes to Have I Been Pwned until the breach check is turned on')
  // Turned off while its first request waits: nothing more goes out, though that one is answered.
  hibpUp = true
  let letGo
  hold = new Promise((r) => (letGo = r))
  await page.getByLabel('Check for breached passwords').check()
  await page.waitForFunction(() => document.querySelector('.breach-check [role=status]'))
  for (let i = 0; i < 50 && !asked.length; i++) await page.waitForTimeout(100)
  await page.getByLabel('Check for breached passwords').uncheck()
  letGo()
  hold = null
  await page.waitForTimeout(800)
  check(asked.length === 1 && (await stat('Breached')) === '–', `turning the breach check off stops it at once (${asked.length} request)`)
  asked.length = 0
  // Locked while a request waits: nothing more goes out either, and after unlocking it starts afresh.
  hold = new Promise((r) => (letGo = r))
  await page.getByLabel('Check for breached passwords').check()
  for (let i = 0; i < 50 && !asked.length; i++) await page.waitForTimeout(100)
  await page.getByRole('button', { name: 'Lock', exact: true }).click()
  await page.getByRole('heading', { name: 'Unlock Plaintext' }).waitFor()
  letGo()
  hold = null
  await page.waitForTimeout(800)
  check(asked.length === 1, `locking stops the breach check (${asked.length} request)`)
  await page.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await page.getByRole('button', { name: 'Unlock' }).click()
  await page.getByRole('button', { name: 'Watchtower' }).click()
  await page.locator('.watch-group', { has: page.getByRole('heading', { name: 'Breached', exact: true }) }).waitFor()
  check((await stat('Breached')) === '2', 'after unlocking, the breach check runs again on its own')
  await page.getByLabel('Check for breached passwords').uncheck()
  asked.length = 0
  hibpUp = false
  await page.getByLabel('Check for breached passwords').check()
  await page.getByRole('button', { name: 'Try again' }).waitFor()
  check(await page.getByText('Have I Been Pwned isn’t answering right now').isVisible(), 'a breach check that couldn’t finish says so, with Try again')
  // Without the list of sites, the passwords' result stands.
  hibpUp = true
  sitesUp = false
  await page.getByRole('button', { name: 'Try again' }).click()
  await page.locator('.watch-group', { hasText: 'Breached' }).getByText('Seen in 42 breaches').first().waitFor()
  check((await stat('Breached')) === '2' && (await stat('Breached sites')) === '–' && (await page.getByRole('button', { name: 'Try again' }).isVisible()), 'the breached passwords are told even when the list of breached sites doesn’t come')
  // The failed requests, as the browser reports them.
  for (let i = errors.length - 1; i >= 0; i--) if (errors[i].includes('status of 503')) errors.splice(i, 1)
  sitesUp = true
  asked.length = 0
  await page.getByRole('button', { name: 'Try again' }).click()
  await page.locator('.watch-group', { has: page.getByRole('heading', { name: 'Breached sites', exact: true }) }).waitFor()
  check((await stat('Breached')) === '2', 'the breach check finds both items with that password')
  check(asked.length > 0 && asked.every((u) => /^https:\/\/api\.pwnedpasswords\.com\/range\/[0-9A-F]{5}$/.test(u)), `only 5 characters of each hash leave the browser (${asked.length} requests)`)
  check(new Set(asked).size === asked.length, 'each password is asked about once')
  const breachedSites = page.locator('.watch-group', { has: page.getByRole('heading', { name: 'Breached sites', exact: true }) })
  check((await stat('Breached sites')) === '1' && (await breachedSites.locator('.title').allTextContents()).join() === 'Shop', 'a site breached after the password was set is a breached site, one breached before it isn’t')
  check(sitesAsked.length > 0 && sitesAsked.every((u) => u === 'https://haveibeenpwned.com/api/v3/breaches'), 'the list of breached sites is asked for whole, never one site')
  check(!leaked.length, `no referrer, cookie or header of ours goes with them${leaked.length ? `: ${leaked.join(', ')}` : ''}`)
  await shot(page, '05b-watchtower')
  // Change: a fresh password, kept in the item's history first, then the editor with it and a link to the site.
  const dialogsBefore = page.dialogs.length
  await page.locator('.watch-group', { hasText: 'Weak passwords' }).getByRole('button', { name: 'Change the password of Forum' }).click()
  await page.getByRole('heading', { name: 'Edit Forum' }).waitFor()
  const fresh = await ed.getByLabel('Password', { exact: true }).inputValue()
  check(fresh !== 'hunter2' && fresh.length >= 16, 'Change opens the editor with a new generated password')
  const open = ed.getByRole('link', { name: 'Open forum.example' })
  check((await open.getAttribute('href')) === 'https://forum.example' && (await open.getAttribute('target')) === '_blank' && (await open.getAttribute('rel')).includes('noopener'), 'the editor links to the site, in a new tab')
  await shot(page, '05c-change')
  await page.getByRole('button', { name: 'Save' }).click()
  await page.getByRole('heading', { name: 'Forum', exact: true }).waitFor()
  check(page.dialogs.length === dialogsBefore, 'saving the change asks nothing (the kept password isn’t taken for another device’s change)')
  check(await page.getByText('Password history (2)').isVisible(), 'the history has the kept new password and the old one')
  const kept = page.locator('.history', { hasText: 'Password history' })
  await kept.locator('summary').click()
  await kept.locator('button[aria-label^="Show"]').nth(1).click()
  check(await kept.getByText(fresh).isVisible(), 'the new password was kept in the history before the website had it')
  const forumNotes = page.locator('.watch-notes')
  await forumNotes.getByText('two-factor sign-in').waitFor()
  check(!(await forumNotes.getByText('easy to guess').count()) && !(await forumNotes.getByText('data breach').count()) && !(await forumNotes.getByRole('button', { name: 'Change password' }).count()), 'a changed password isn’t weak any more, and the breach check’s word on the old one is gone')
  // The notes on an item.
  await page.locator('.row', { hasText: 'Shop' }).click()
  const notes = page.locator('.watch-notes')
  await notes.waitFor()
  check(
    (await notes.getByText('appeared in 42 data breaches').isVisible()) && (await notes.getByText('Shop had a data breach on').isVisible()) && (await notes.getByText('easy to guess').isVisible()) && (await notes.getByText('doesn’t use https').isVisible()) && !(await notes.getByText('reused').count()),
    'an item shows its breach, weak and http notes inline, and is no longer reused',
  )
  check(await notes.getByRole('button', { name: 'Change password' }).isVisible(), 'the notes offer Change')
  await shot(page, '05d-item-notes')
  // Deleted, it has nothing to change: no notes in Recently Deleted.
  await page.getByRole('button', { name: 'Delete', exact: true }).click()
  await page.getByRole('button', { name: 'Recently Deleted' }).click()
  await page.locator('.row', { hasText: 'Shop' }).click()
  await page.getByRole('button', { name: 'Restore' }).waitFor()
  check(!(await page.locator('.watch-notes').count()), 'a deleted item shows no Watchtower notes')
  await page.getByRole('button', { name: 'Restore' }).click()
  await page.getByRole('button', { name: 'All items' }).click()
  await page.locator('.row', { hasText: 'Shop' }).waitFor()
  // Dismissing a two-factor suggestion (UI.md "Watchtower" → Dismissing): from the item's note, gone at once with Undo
  // on the toast; from Watchtower's row into Dismissed, and back with Show again.
  await page.locator('.row', { hasText: 'Forum' }).click()
  const tfaNote = page.locator('.watch-notes', { hasText: 'two-factor sign-in' })
  await tfaNote.getByRole('button', { name: 'Dismiss' }).click()
  await page.locator('#toast', { hasText: 'Stopped suggesting two-factor for Forum' }).waitFor()
  await page.locator('.watch-notes').waitFor({ state: 'detached' })
  check(true, 'Dismiss takes the two-factor note off the item at once')
  await page.locator('#toast').getByRole('button', { name: 'Undo' }).click()
  await tfaNote.waitFor()
  check(true, 'Undo on the toast brings it back')
  await page.getByRole('button', { name: 'Watchtower' }).click()
  const tfa = page.locator('.watch-group', { has: page.getByRole('heading', { name: 'Two-factor available' }) })
  const noTfa = +(await stat('No 2FA'))
  await tfa.getByRole('button', { name: 'Dismiss Forum' }).click()
  const dismissed = page.locator('.watch-group', { hasText: 'Dismissed' })
  await dismissed.locator('li', { hasText: 'Forum' }).getByRole('button', { name: 'Show again' }).waitFor()
  check(!(await tfa.locator('.title', { hasText: /^Forum$/ }).count()) && +(await stat('No 2FA')) === noTfa - 1, 'a dismissed item leaves Two-factor available and the count, into Dismissed')
  check(await page.evaluate(() => /Show again/.test(document.activeElement?.textContent ?? '')), 'the focus follows the item to Show again')
  await shot(page, '05e-dismissed')
  await dismissed.locator('li', { hasText: 'Forum' }).getByRole('button', { name: 'Show again' }).click()
  await tfa.locator('.title', { hasText: /^Forum$/ }).waitFor()
  check(!(await dismissed.count()) && +(await stat('No 2FA')) === noTfa, 'Show again brings it back')
  // Copies of one login, on a site that takes passkeys (UI.md "Watchtower" → Duplicates).
  await page.getByRole('button', { name: 'All items' }).click()
  for (const [title, password, notes] of [['Wiki', 'first-of-two-passwords-1', ''], ['Wiki copy', 'second-of-two-passwords-2', 'From the old laptop']]) {
    await page.getByRole('button', { name: /New item/ }).first().click()
    await ed.getByLabel('Title').fill(title)
    await ed.getByLabel('Username', { exact: true }).fill('alice')
    await ed.getByLabel('Password', { exact: true }).fill(password)
    await ed.getByLabel('Website 1').fill('https://github.com')
    if (notes) await ed.getByLabel('Notes', { exact: true }).fill(notes)
    await page.getByRole('button', { name: 'Save' }).click()
    await page.locator('.item h2', { hasText: new RegExp(`^${title}$`) }).waitFor()
  }
  check(await page.locator('.watch-notes').getByText('This looks like a copy of 1 other item in this vault.').isVisible(), 'a copy says so on the item')
  check(await page.locator('.watch-notes').getByText('This site takes passkeys.').isVisible(), 'and that its site takes passkeys')
  await page.getByRole('button', { name: 'Watchtower' }).click()
  const copies = page.locator('.watch-group', { has: page.getByRole('heading', { name: 'Duplicates' }) })
  check((await stat('Duplicates')) === '2' && (await stat('No passkey')) === '2' && (await copies.locator('.watch-copies').count()) === 1, 'two copies are one group')
  await shot(page, '05f-duplicates')
  await copies.getByRole('button', { name: /^Dismiss/ }).click()
  await copies.waitFor({ state: 'detached' })
  check((await dismissed.locator('li', { hasText: 'Duplicates' }).count()) === 2, 'Dismiss hides the group')
  await page.locator('#toast').getByRole('button', { name: 'Undo' }).click()
  await copies.waitFor()
  await copies.getByRole('button', { name: 'Merge the copies of' }).click()
  const merging = page.getByRole('dialog', { name: 'Merge 2 items into one?' })
  check(await merging.getByText('Their passwords are different.').isVisible(), 'Merge… asks first, and says the passwords differ')
  await shot(page, '05g-merge')
  await merging.getByRole('radio', { name: /^Wiki(?! copy)/ }).check()
  await merging.getByRole('button', { name: 'Merge', exact: true }).click()
  await page.locator('#toast', { hasText: 'Merged into Wiki' }).waitFor()
  await copies.waitFor({ state: 'detached' })
  await page.getByRole('button', { name: 'All items' }).click()
  await page.locator('.row', { hasText: 'Wiki' }).click()
  await page.locator('.item h2', { hasText: /^Wiki$/ }).waitFor()
  check((await page.locator('.item').getByText('From the old laptop').isVisible()) && !(await page.locator('.row', { hasText: 'Wiki copy' }).count()) && (await page.getByText('Password history (1)').isVisible()), 'the one kept has the other’s notes and its password in the history')
  await page.getByRole('button', { name: 'Delete', exact: true }).click()
  await page.getByRole('button', { name: 'All items' }).click()
  // WebKit drops a closing page's logout while requests are routed.
  await page.unroute('https://api.pwnedpasswords.com/**')
  await page.unroute('https://haveibeenpwned.com/**')

  // ---------- A search during a sync ----------
  // The vaults answer one call at a time, so its own answer waits for the server: the titles that match show meanwhile.
  {
    let go
    const held = new Promise((r) => (go = r))
    await page.route(`${server}/v1/vaults/**`, async (r) => (r.request().method() === 'GET' && (await held), r.continue().catch(() => {})))
    await nav('All items').click()
    await page.waitForFunction(() => document.querySelectorAll('.list .row').length > 1)
    const pulling = page.waitForRequest((r) => r.url().includes('/v1/vaults/') && r.method() === 'GET')
    await page.getByRole('button', { name: 'Main menu' }).click()
    await page.getByRole('menuitem', { name: 'Sync now' }).click()
    await pulling
    await page.getByRole('searchbox').fill('vis')
    await page.waitForFunction(() => document.querySelectorAll('.list .row').length === 1 && document.querySelector('.list .row.on')?.textContent.includes('Visa'), null, { timeout: 2000 })
    check(true, 'a search during a sync shows its matches at once')
    go()
    await page.unroute(`${server}/v1/vaults/**`)
    await page.getByRole('searchbox').fill('')
    await page.waitForFunction(() => document.querySelectorAll('.list .row').length > 1)
  }

  // ---------- Locking ----------
  // A Save still waiting its turn behind a sync when Plaintext locks is kept, and is there after unlocking (#1814).
  let syncGo
  const syncHeld = new Promise((r) => (syncGo = r))
  await page.route(`${server}/v1/vaults/**`, async (r) => (r.request().method() === 'GET' && (await syncHeld), r.continue().catch(() => {})))
  await page.locator('.row', { hasText: 'Visa' }).click()
  await page.getByRole('button', { name: 'Edit', exact: true }).click()
  await ed.getByLabel('Notes', { exact: true }).fill('Saved as Plaintext locked')
  const pulling = page.waitForRequest((r) => r.url().includes('/v1/vaults/') && r.method() === 'GET')
  await page.getByRole('button', { name: 'Main menu' }).click()
  await page.getByRole('menuitem', { name: 'Sync now' }).click()
  await pulling
  await page.getByRole('button', { name: 'Save' }).click()
  await page.getByRole('button', { name: 'Lock', exact: true }).click()
  await page.getByRole('heading', { name: 'Unlock Plaintext' }).waitFor()
  syncGo()
  await page.unroute(`${server}/v1/vaults/**`)
  check(await page.getByText(`alice on ${HOST}`).isVisible(), 'the lock screen names the account')
  await page.getByLabel('Password', { exact: true }).fill('wrong password')
  await page.getByRole('button', { name: 'Unlock' }).click()
  await page.locator('.error:not(:empty)').waitFor()
  check(true, 'a wrong password is refused')
  await page.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await page.getByRole('button', { name: 'Unlock' }).click()
  await page.locator('.row', { hasText: 'Visa' }).waitFor()
  check(true, 'unlocking brings the items back')
  await page.locator('.row', { hasText: 'Visa' }).click()
  await page.getByRole('button', { name: 'Edit', exact: true }).click()
  const lateNotes = await ed.getByLabel('Notes', { exact: true }).inputValue()
  check(lateNotes === 'Saved as Plaintext locked', `a Save waiting behind a sync as Plaintext locked is kept (“${lateNotes}”)`)
  await page.getByRole('button', { name: 'Cancel' }).click()
  const visaId = await page.evaluate(() => JSON.parse(localStorage.getItem('home:lastItem')).id)
  // The logout a closing page sends outlives it, out of Playwright's sight: count the server's sessions instead.
  const before = sessions()
  await page.reload()
  await page.getByRole('heading', { name: 'Unlock Plaintext' }).waitFor()
  for (let i = 0; i < 30 && sessions() >= before; i++) await page.waitForTimeout(100)
  check(sessions() === before - 1, 'reloading locks, and ends the session on the server as the page goes')
  // An item link that comes while Plaintext is locked waits for the unlock.
  await page.evaluate((l) => (location.hash = l), itemLink.replace(/^.*#/, '#').replace(/[0-9a-f]{32}$/, visaId))

  // One tab at a time. A Save is kept in this browser's copies before its push goes out, so a push still out when the
  // other tab takes over loses nothing: the other tab has the change, and sends it.
  await page.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await page.getByRole('button', { name: 'Unlock' }).click()
  await page.locator('.item h2', { hasText: 'Visa' }).waitFor()
  check(!(await page.evaluate(() => location.hash)), 'an item link opened while locked asks to unlock, then shows the item')
  // A built-in field's name shows translated, and saving the item leaves it in English.
  const inLanguage = async (lang) => {
    await page.evaluate((l) => (l ? localStorage.setItem('plaintext-lang', l) : localStorage.removeItem('plaintext-lang')), lang)
    await page.reload()
    await page.locator('input[type=password]').fill(PASSWORD)
    await page.locator('button[type=submit]').click()
    await page.locator('.row', { hasText: 'Visa' }).click()
    await page.locator('.item h2', { hasText: 'Visa' }).waitFor()
  }
  const names = () => ed.locator('.label-input').evaluateAll((all) => all.map((i) => i.value))
  const de = JSON.parse(readFileSync(new URL('../../i18n/de.json', import.meta.url)))
  await inLanguage('de')
  await page.getByRole('button', { name: de.Edit, exact: true }).click()
  const german = await names()
  await ed.getByLabel(de.Notes, { exact: true }).fill('Auf Deutsch gespeichert')
  await page.getByRole('button', { name: de.Save, exact: true }).click()
  await page.getByText('Auf Deutsch gespeichert').or(page.getByRole('button', { name: de['Show {label}'].replace('{label}', de.Notes) })).first().waitFor()
  await inLanguage(null)
  await page.getByRole('button', { name: 'Edit', exact: true }).click()
  const english = await names()
  check(german.includes(de['Expiry date']) && german.includes('Sort code') && english.includes('Expiry date') && english.includes('Sort code') && !english.includes(de['Expiry date']), `a built-in field’s name shows in German and is still kept in English (${german.join(', ')} | ${english.join(', ')})`)
  check((await ed.getByLabel('Notes', { exact: true }).inputValue()) === 'Auf Deutsch gespeichert', 'after a save in German')
  await page.getByRole('button', { name: 'Cancel' }).click()
  await page.locator('.row', { hasText: 'Visa' }).click()
  await page.getByRole('button', { name: 'Edit', exact: true }).click()
  await ed.getByRole('textbox', { name: 'Notes' }).fill('Kept while taken over')
  let release
  const gate = new Promise((r) => (release = r))
  await page.route(`${server}/v1/vaults/**`, async (r) => (r.request().method() === 'GET' ? r.continue() : (await gate, r.abort())))
  const pushing = page.waitForRequest((r) => r.url().includes('/v1/vaults/') && r.method() !== 'GET')
  await page.getByRole('button', { name: 'Save' }).click()
  await pushing
  const second = await newPage(ctx)
  await second.goto(APP)
  await second.getByRole('heading', { name: 'Plaintext is open in another tab' }).waitFor()
  await second.getByRole('button', { name: 'Use Plaintext here' }).click()
  await second.getByRole('heading', { name: 'Unlock Plaintext' }).waitFor()
  await page.getByRole('heading', { name: 'Plaintext is open in another tab' }).waitFor()
  check(true, 'a second tab takes over and the first steps back')
  release()
  await second.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await second.getByRole('button', { name: 'Unlock' }).click()
  await second.locator('.row', { hasText: 'Visa' }).click()
  await second.getByRole('button', { name: 'Edit', exact: true }).click()
  const keptNotes = await second.locator('form.editor').getByRole('textbox', { name: 'Notes' }).inputValue()
  await second.locator('form.editor').getByRole('button', { name: 'Cancel' }).click()
  check(keptNotes === 'Kept while taken over' && !(await page.getByText('the change may not have been kept').isVisible()), 'a Save whose push was out when another tab took over is in that tab, and nothing says it was lost')
  await page.unroute(`${server}/v1/vaults/**`)
  // The aborted push, as a browser reports a request that failed.
  for (let i = errors.length - 1; i >= 0; i--) if (/net::ERR_FAILED|Failed to fetch/.test(errors[i])) errors.splice(i, 1)
  await second.close()

  // ---------- Another browser signs in with the kit ----------
  const other = await browser.newContext({ viewport: { width: 390, height: 844 }, colorScheme: 'dark', isMobile: CHROME, hasTouch: true })
  const phone = await newPage(other)
  await phone.goto(APP)
  await phone.getByRole('button', { name: 'Sign in' }).click()
  await phone.getByRole('button', { name: 'Continue' }).click()
  // Or it shows a code for a signed-in phone to scan (the apps answer it; the wasm tests cover the answer). Once
  // the code is gone (five minutes, or answered), it offers a new one.
  await phone.getByRole('button', { name: 'Show a code to scan' }).click()
  await phone.getByText('Waiting for your phone…').waitFor()
  check(await phone.getByRole('img', { name: 'Sign-in code for your phone' }).isVisible(), 'signing in can show a code for a phone to scan')
  sql('DELETE FROM pairings')
  await phone.getByText('This code expired: show a new one.').waitFor()
  await phone.getByRole('button', { name: 'Refresh the code' }).click()
  await phone.getByText('Waiting for your phone…').waitFor()
  check(+sql('SELECT count(*) FROM pairings').toString() === 1, 'an expired code can be refreshed')
  await phone.getByRole('button', { name: 'Back', exact: true }).click()
  await phone.getByLabel('Secret Key').fill(secretKey)
  await phone.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await phone.getByRole('button', { name: 'Sign in' }).click()
  await phone.locator('.row', { hasText: 'Visa' }).waitFor()
  check((await phone.locator('.row').count()) === 5, 'the other browser has the same items')
  await shot(phone, '06-phone-list-dark')
  await phone.locator('.row', { hasText: 'Visa' }).click()
  await phone.locator('.item h2', { hasText: 'Visa' }).waitFor()
  check(!(await phone.locator('.pane').isVisible()), 'on a phone an item takes the whole screen')
  check((await fetched(phone, 'receipt.txt')).toString() === 'paid in full', 'another browser downloads the attachment')
  await shot(phone, '07-phone-detail-dark')
  // The browser's Back goes back over what's open, one thing at a time, and leaves only from the list.
  const layer = () => phone.evaluate(() => history.state?.layer ?? 0)
  const goBack = () => phone.goBack().then(() => phone.waitForTimeout(400))
  check((await layer()) === 1, 'an open item has an entry in the browser’s history')
  await phone.getByRole('button', { name: 'Edit', exact: true }).first().click()
  await phone.locator('form.editor').waitFor()
  await goBack()
  check(!(await phone.locator('form.editor').count()) && (await phone.locator('.item h2').isVisible()), 'Back from the editor shows the item')
  await goBack()
  check((await phone.locator('.pane').isVisible()) && (await layer()) === 0, 'Back from an item shows the list')
  await phone.setViewportSize({ width: 360, height: 740 })
  await phone.getByRole('button', { name: 'Main menu' }).click()
  await phone.waitForTimeout(200)
  const menuBox = await phone.getByRole('menu').boundingBox()
  check(menuBox.x >= 0 && menuBox.x + menuBox.width <= 360, `the main menu fits a phone (${JSON.stringify(menuBox)})`)
  await shot(phone, '07b-phone-menu-dark')
  await phone.getByRole('menuitem', { name: 'Settings' }).click()
  await phone.getByRole('heading', { name: 'Settings', exact: true }).waitFor()
  await goBack()
  check(await phone.locator('.pane').isVisible(), 'Back from Settings shows the list')
  await phone.setViewportSize({ width: 390, height: 844 })
  await phone.locator('.row', { hasText: 'Visa' }).click()
  await phone.locator('.item h2', { hasText: 'Visa' }).waitFor()
  await phone.getByRole('button', { name: 'Back to the list' }).click()
  await phone.waitForTimeout(400)
  check((await layer()) === 0, 'the page’s own Back takes its entry along')
  await phone.getByRole('button', { name: 'Vaults', exact: true }).click()
  await phone.getByRole('button', { name: 'Recently Deleted' }).waitFor()
  await phone.waitForTimeout(400)
  await shot(phone, '08-phone-vaults-dark')
  await phone.getByRole('button', { name: 'Watchtower' }).click()
  await phone.getByRole('heading', { name: 'Watchtower' }).waitFor()
  await phone.waitForTimeout(400)
  check(await phone.evaluate(() => document.documentElement.scrollWidth <= innerWidth), 'Watchtower fits a phone’s width')
  check(!(await phone.getByLabel('Check for breached passwords').isChecked()), 'the breach check is off until it’s turned on in this browser')
  await shot(phone, '08b-phone-watchtower-dark')
  await phone.getByRole('button', { name: 'Back', exact: true }).click()
  await phone.getByRole('heading', { name: 'Watchtower' }).waitFor({ state: 'detached' })

  // ---------- The plan (UI.md "Plan") ----------
  // Unlocking syncs, so it brings what the server now says about the plan; locking leaves the list showing.
  /** A phone's side menu, if it's shut (a desktop always shows it). */
  const side = async () => {
    const menu = phone.getByRole('button', { name: 'Vaults', exact: true })
    if ((await menu.isVisible()) && !(await phone.locator('.shell.side-open').count())) await menu.click()
  }
  const relock = async () => {
    await side()
    await phone.getByRole('button', { name: 'Lock', exact: true }).click()
    await phone.getByLabel('Password', { exact: true }).fill(PASSWORD)
    await phone.getByRole('button', { name: 'Unlock' }).click()
    await phone.locator('.row', { hasText: 'Visa' }).waitFor()
  }
  const settings = async () => {
    await side()
    await phone.getByRole('button', { name: 'Settings', exact: true }).click()
    await phone.locator('.settings[data-plans]').waitFor()
    await phone.waitForTimeout(400) // a phone's side menu slides shut
  }
  /** The account's page, from its heading: its plan is the first thing there. */
  const account = async () => {
    await side()
    await phone.locator('.side .account').click()
    await phone.getByRole('button', { name: 'Back to Settings' }).waitFor()
    await phone.locator('.settings[data-plans]').waitFor()
    await phone.waitForTimeout(400)
  }
  const leaveAccount = async () => {
    await phone.getByRole('button', { name: 'Back to Settings' }).click()
    await phone.getByRole('button', { name: 'Back', exact: true }).click()
    await phone.getByRole('heading', { name: 'Settings' }).waitFor({ state: 'detached' })
  }
  const plan = phone.locator('.plan')
  /** Seconds since the epoch at a local time `days` days from today (the app counts local calendar days). */
  const localDay = (days, h, m = 0, s = 0) => {
    const d = new Date()
    return Math.floor(new Date(d.getFullYear(), d.getMonth(), d.getDate() + days, h, m, s) / 1000)
  }
  // A trial with two weeks left: its end, the days left and where to pay, naming the account.
  sql(`INSERT INTO plans(account_id, name, quota, until) SELECT id, 'trial', NULL, ${localDay(14, 12)} FROM accounts WHERE username = 'alice'`)
  await relock()
  await account()
  await plan.getByText('Trial, until').waitFor()
  check(await phone.locator('.settings > :nth-child(2)').evaluate((x) => x.matches('.plan')), 'the plan is the first thing on the account’s page')
  check(await plan.getByText('14 days left').isVisible(), 'a trial says how many days are left')
  const subscribe = plan.getByRole('link', { name: 'Subscribe at buy.stripe.com' })
  const href = await subscribe.getAttribute('href')
  check(href.startsWith(`${CHECKOUT}?client_reference_id=`) && (await subscribe.getAttribute('target')) === '_blank' && (await subscribe.getAttribute('rel')).includes('noopener'), 'Subscribe opens the Stripe page naming the account, in a new tab')
  check(!(await plan.getByText('read-only').count()), 'a current plan isn’t read-only')
  await shot(phone, '09-phone-plan-trial-dark')
  /** The plan line once the trial ends at `until` (null: no end), after the next sync. */
  const trialLine = async (until) => {
    sql(`UPDATE plans SET until = ${until}`)
    await leaveAccount()
    await relock()
    await account()
    return (await plan.locator('p').first().textContent()).trim()
  }
  check((await trialLine(localDay(1, 12))).endsWith('· 1 day left'), 'a trial ending tomorrow has 1 day left')
  // In the last minutes of the day the plan could end before the sync; tomorrow's run checks it.
  if (new Date().getHours() * 60 + new Date().getMinutes() < 23 * 60 + 58) check((await trialLine(localDay(0, 23, 59, 59))).endsWith('· ends today'), 'a trial ending today says so')
  check((await trialLine('NULL')) === 'Plan: Trial', 'a trial without an end shows just its name')
  // Lapsed by the server's clock: read-only on the banner and in Settings, and still offered the checkout.
  sql(`UPDATE plans SET until = CAST(strftime('%s', 'now') AS INTEGER) - 86400`)
  await leaveAccount()
  await relock()
  check(await phone.locator('.banner').getByText('read-only until the plan is renewed').isVisible(), 'sync says the account is read-only on the banner')
  await account()
  await plan.getByText('This account is read-only until its plan is renewed').waitFor()
  check(await plan.getByText('Trial, ended').isVisible() && !(await plan.getByText('left').count()), 'a lapsed plan says when it ended')
  check(await plan.getByRole('link', { name: 'Subscribe at buy.stripe.com' }).isVisible(), 'a lapsed plan still offers the checkout')
  await shot(phone, '10-phone-plan-lapsed-dark')
  await phone.emulateMedia({ colorScheme: 'light' })
  await phone.setViewportSize({ width: 1280, height: 820 })
  await phone.waitForTimeout(400)
  await shot(phone, '11-plan-lapsed-light')
  // A tablet: Settings covers the list and its menu button, so it keeps Back, and Esc leaves it too.
  await phone.setViewportSize({ width: 900, height: 820 })
  await phone.getByRole('button', { name: 'Back to Settings' }).click()
  check(await phone.getByRole('button', { name: 'Back', exact: true }).isVisible(), 'on a tablet, Settings has a way back')
  await phone.keyboard.press('Escape')
  await phone.locator('.row', { hasText: 'Visa' }).waitFor()
  check(!(await phone.getByRole('heading', { name: 'Settings' }).count()), 'Esc leaves Settings')
  // Paid through Stripe (a subscription the webhook recorded): Manage opens Stripe's portal, and Subscribe goes.
  sql(`UPDATE plans SET name = 'personal', until = ${localDay(30, 12)}`)
  sql(`INSERT INTO billing(customer, account_id, until) SELECT 'cus_webapp', id, ${localDay(30, 12)} FROM accounts WHERE username = 'alice'`)
  await relock()
  await account()
  const manage = plan.getByRole('link', { name: 'Manage subscription at billing.stripe.com' })
  await manage.waitFor()
  check((await manage.getAttribute('href')) === PORTAL && (await manage.getAttribute('target')) === '_blank' && !(await plan.getByText('Subscribe at').count()), 'a plan paid through Stripe offers Manage subscription, at Stripe’s portal')
  await leaveAccount()
  // Gone again, so the flows below can write: nothing about plans after the next sync.
  sql(`DELETE FROM billing`)
  sql(`DELETE FROM plans`)
  await relock()
  await account()
  check(!(await phone.getByText('Plan:').count()) && !(await phone.locator('.banner').getByText('read-only').count()), 'without a plan, nothing about plans is left')
  await phone.getByRole('button', { name: 'Back to Settings' }).click()

  // ---------- Import and export (UI.md "Import / Export") ----------
  await phone.emulateMedia({ colorScheme: 'dark' })
  await phone.setViewportSize({ width: 390, height: 844 })
  const sheetOf = (title) => phone.locator('dialog[open]', { has: phone.getByRole('heading', { name: title }) })
  const imp = sheetOf('Import')
  /** Settings, unless it's open already. */
  const inSettings = async () => (await phone.locator('.settings').count()) || settings()
  let accounts // the Account choices the last importFile saw
  /** Import…, the format, then Choose file… and the file, which the sheet reads before writing anything. */
  const importFile = async (format, file, open = async () => (await inSettings(), await phone.getByRole('button', { name: 'Import…' }).click())) => {
    await open()
    await imp.getByLabel('From').selectOption(format)
    accounts = await imp.getByLabel('Account', { exact: true }).count()
    const chooser = phone.waitForEvent('filechooser')
    await imp.getByRole('button', { name: 'Choose file…' }).click()
    await (await chooser).setFiles(file)
  }
  const pux = { name: 'export.1pux', mimeType: 'application/zip', buffer: PUX }
  // A 1PUX is read first: its vaults, their counts and where each goes (Personal to the default vault, Shared made).
  await importFile('1pux', pux)
  await imp.getByText('8 items, 1 attachment (1 KB) in export.1pux').waitFor()
  check(!accounts, 'one account: no account to choose')
  check((await imp.getByText('7 items, 1 attachment (1 KB) → your vault Personal').isVisible()) && (await imp.getByText('1 item → new vault Shared').isVisible()) && (await imp.getByText('Makes Shared').isVisible()), 'a 1PUX is read first: each of its vaults with its counts and where it goes')
  await shot(phone, '12-phone-import-dark')
  // Stopped while it makes Shared: nothing comes in, and the end says what it made.
  let letVault
  const vaultHeld = new Promise((r) => (letVault = r))
  await phone.route(`${server}/v1/vaults`, async (r) => (r.request().method() === 'POST' && (await vaultHeld), r.continue()))
  const making = phone.waitForRequest((r) => r.url().endsWith('/v1/vaults') && r.method() === 'POST')
  await imp.getByRole('button', { name: 'Create 1 vault and import' }).click()
  await making
  check(await imp.getByText('Making vaults…').isVisible(), 'the bar says what it’s doing')
  await phone.keyboard.press('Escape')
  await sheetOf('Stop importing?').getByRole('button', { name: 'Stop', exact: true }).click()
  letVault()
  await imp.getByText('Stopped after 0 of 8 items').waitFor()
  check(await imp.getByText('Nothing was imported. It made the vault Shared. You can import this file again.').isVisible(), 'a stop before any item says nothing came in, and names the vault it made')
  await phone.unroute(`${server}/v1/vaults`)
  await imp.getByRole('button', { name: 'Done' }).click()
  // Again, into vaults named as in the file: Shared is there now, and the picture is uploaded.
  await importFile('1pux', pux)
  await imp.getByText('1 item → your vault Shared').waitFor()
  await imp.getByRole('button', { name: 'Import', exact: true }).click()
  await imp.getByText('Imported 8 items.').waitFor()
  check(await imp.getByText('1Password’s export file doesn’t include passkeys').isVisible() && (await imp.getByText('Delete the export file now').isVisible()), 'a 1PUX import says passkeys don’t come along and to delete the file')
  check(await imp.getByText("1 related item wasn't linked").isVisible(), 'and that a link to an item in another vault was left out')
  check((await imp.locator('.import-parts li', { hasText: 'Personal' }).innerText()).includes('7 items, 1 attachment (1 KB)') && (await imp.locator('.import-parts li', { hasText: 'Shared' }).innerText()).includes('1 item'), 'the end lists each vault it went into')
  await shot(phone, '13-phone-imported-dark')
  await imp.getByRole('button', { name: 'Done' }).click()
  await phone.getByRole('button', { name: 'Back', exact: true }).click()
  await phone.locator('.row', { hasText: 'Credit Card' }).click()
  await phone.locator('.related', { hasText: 'Login' }).waitFor()
  await phone.getByRole('button', { name: 'Back to the list' }).click()
  await phone.locator('.row', { hasText: 'KeePassXC Logo' }).click()
  await phone.getByText('keepassxc.png').waitFor()
  check(true, 'the 1PUX’s attachment came along')
  await phone.getByRole('button', { name: 'Back to the list' }).click()
  await side()
  await phone.locator('.side .nav', { hasText: 'Shared' }).waitFor({ timeout: 5000 }).catch(async () => log(await phone.locator('.side').innerText()))
  check(await phone.locator('.side .nav', { hasText: 'Shared' }).isVisible(), 'the file’s Shared vault was made')
  await phone.keyboard.press('Escape')
  // A file it can't read says why, and the sheet stays to try another.
  await importFile('bitwarden', { name: 'x.json', mimeType: 'application/json', buffer: Buffer.from('not json') })
  await imp.getByText("Couldn't import that file: not JSON").waitFor()
  check(await imp.getByRole('button', { name: 'Choose file…' }).isEnabled(), 'a file it can’t read is refused, and the sheet stays')
  await imp.getByRole('button', { name: 'Cancel' }).click()
  // Bitwarden's zip: its attachments come along. Without vaults in it, the summary asks only Into.
  await importFile('bitwarden', { name: 'bw.zip', mimeType: 'application/zip', buffer: zip({ 'data.json': Buffer.from('{"encrypted":false,"items":[{"type":2,"name":"Scan"}]}'), 'attachments/Scan/scan.txt': Buffer.from('scan') }) })
  await imp.getByText('1 item, 1 attachment (1 KB) in bw.zip').waitFor()
  check(!/null|false/.test(await imp.innerText()), 'a Bitwarden zip is read with its attachments, and nothing stray is shown')
  await imp.getByRole('button', { name: 'Cancel' }).click()
  // A CSV from Shared's own Import, so Into starts on Shared, while the server can't be reached: kept here, said
  // so, and sent with the next sync.
  const onServer = () => +sql('SELECT count(*) FROM items').toString()
  const stored = onServer()
  let releasePush
  const held = new Promise((r) => (releasePush = r))
  await phone.route(`${server}/v1/vaults/*`, async (r) => (r.request().method() === 'PUT' ? (await held, r.abort()) : r.continue()))
  const fromShared = async () => {
    await phone.keyboard.press('Escape') // out of Settings
    await side()
    await phone.locator('.side .nav', { hasText: 'Shared' }).click()
    await phone.locator('.vault-bar').getByRole('button', { name: 'Import into Shared…' }).click()
  }
  await importFile('csv', { name: 'x.csv', mimeType: 'text/csv', buffer: Buffer.from('name,url,username,password\nMail,https://mail.example,me@example.com,s3cret\n') }, fromShared)
  await imp.getByLabel('Into').waitFor()
  check((await imp.getByLabel('Into').locator('option:checked').innerText()) === 'Shared', 'Into starts on the vault in view')
  const pushed = phone.waitForRequest((r) => r.url().includes('/v1/vaults/') && r.method() === 'PUT')
  await imp.getByRole('button', { name: 'Import into Shared' }).click()
  await pushed
  // While it runs, Esc asks whether to stop, and Esc again keeps importing: the sheet stays for the result.
  await phone.keyboard.press('Escape')
  await sheetOf('Stop importing?').waitFor()
  await phone.keyboard.press('Escape')
  await phone.waitForTimeout(200) // a close comes as its own event, after the key
  check((await imp.isVisible()) && !(await sheetOf('Stop importing?').count()), 'while it runs, Esc asks whether to stop it, and Esc again keeps importing')
  releasePush()
  await imp.getByText('Imported 1 item.').waitFor()
  check(await imp.getByText('go to the server with the next sync').isVisible() && (await imp.getByText('Don\'t import this file again').isVisible()), 'a push that failed is said, with not to import the file again')
  const ended = await imp.innerText()
  check(!ended.includes('Delete the export file now') && !ended.includes('false'), 'and nothing about deleting the file yet')
  check(onServer() === stored, 'the import that couldn’t reach the server is only in this browser')
  await phone.unroute(`${server}/v1/vaults/*`)
  for (let i = errors.length - 1; i >= 0; i--) if (/net::ERR_FAILED|Failed to fetch|Load failed|cancelled/.test(errors[i])) errors.splice(i, 1)
  await imp.getByRole('button', { name: 'Done' }).click()
  await relock()
  check(onServer() === stored + 1, 'the next sync sends it')
  // Export: every vault as Bitwarden JSON (archived items too), or one vault, never Recently Deleted.
  const exportFile = async (which) => {
    await inSettings()
    await phone.getByRole('button', { name: 'Export…' }).click()
    const ex = sheetOf('Export')
    await ex.getByLabel('Export').selectOption({ label: which })
    const download = phone.waitForEvent('download')
    await ex.getByRole('button', { name: 'Save file' }).click()
    const d = await download
    check(d.suggestedFilename() === 'Plaintext export.json', `the export is saved as Plaintext export.json (${which})`)
    return JSON.parse(readFileSync(await d.path(), 'utf8')).items.map((i) => i.name)
  }
  const every = await exportFile('Every vault')
  check(every.includes('Mail') && every.includes('Login item archived') && every.includes('Visa') && !every.some((n) => n.startsWith('GitHub')), `every vault comes out, archived too, never Recently Deleted (${every.length} items)`)
  await phone.getByText('Exported.').waitFor()
  check(!(await phone.locator('dialog[open]').count()), 'the sheet closes once the file is saved')
  check((await exportFile('Shared')).sort().join() === 'Login item archived,Mail', 'one vault comes out alone')
  await phone.emulateMedia({ colorScheme: 'light' })
  await phone.setViewportSize({ width: 1280, height: 820 })
  await phone.waitForTimeout(400) // the side menu slides into place
  await inSettings()
  await phone.getByRole('button', { name: 'Export…' }).click()
  await sheetOf('Export').waitFor()
  await shot(phone, '14-export-light')
  await phone.keyboard.press('Escape')
  check(!(await phone.locator('dialog[open]').count()), 'Esc closes the sheet')
  // Safari doesn't focus a button it clicks, so there the focus was never on it.
  if (CHROME) check(await phone.evaluate(() => document.activeElement?.textContent === 'Export…'), 'closing it gives the focus back to its button')
  await other.close()

  // ---------- The app on another origin, as getplaintext.org is to a vault server (CORS) ----------
  const away = await browser.newContext({ viewport: { width: 1280, height: 820 } })
  // A clock the test can move: time still flows, but it can jump as it does for a tab that slept.
  await away.clock.install()
  const cross = await newPage(away)
  await cross.goto(`${elsewhere}/app/`)
  await cross.getByRole('button', { name: 'Create account' }).click()
  await cross.getByText('Another server').click()
  await cross.getByLabel('Server address').fill(server)
  await cross.getByRole('button', { name: 'Continue' }).click()
  await cross.getByRole('heading', { name: 'Create your account' }).waitFor()
  await cross.getByLabel('Invite code').waitFor()
  check(true, 'another origin reaches the server (its preflights pass) and sees it needs an invite')
  // No invite: the API refuses, through CORS, with its own words.
  await cross.getByLabel('Username', { exact: true }).fill('carol')
  await cross.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await cross.getByLabel('Invite code').fill('nope.nope')
  await cross.getByRole('button', { name: 'Create account' }).click()
  await cross.locator('.error:not(:empty)').waitFor()
  check(!/reach/i.test(await cross.locator('.error').textContent()), 'the server’s refusal comes back across origins')
  // Sign in there with alice's kit and save an item.
  await cross.getByRole('button', { name: 'Back', exact: true }).click()
  await cross.getByRole('button', { name: 'Back', exact: true }).click()
  await cross.getByRole('button', { name: 'Sign in' }).click()
  await cross.getByText('Another server').click()
  await cross.getByLabel('Server address').fill(server)
  await cross.getByRole('button', { name: 'Continue' }).click()
  await cross.getByLabel('Secret Key').fill(secretKey)
  await cross.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await cross.getByRole('button', { name: 'Sign in' }).click()
  await cross.locator('.row', { hasText: 'Visa' }).waitFor()
  await cross.getByRole('button', { name: 'New item', exact: true }).click()
  await cross.locator('form.editor').getByLabel('Title').fill('Saved across origins')
  await cross.locator('form.editor').getByLabel('One-time code').fill('GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ')
  await cross.getByRole('button', { name: 'Save' }).click()
  await cross.locator('.item h2', { hasText: 'Saved across origins' }).waitFor()
  check(true, 'an app on another origin signs in and saves through CORS')

  // Another browser has the item open when this one changes it; after its background sync, Edit there
  // must start from that change, not from the copy drawn before it (a save writes every field back).
  // Save shows the change here before the server has it: the other browser may sync only once it does.
  const saved = async (p) => {
    const sent = p.waitForResponse((r) => r.url().includes('/v1/vaults/') && r.request().method() === 'PUT' && r.ok())
    await p.getByRole('button', { name: 'Save' }).click()
    await sent
  }
  const dev2 = await browser.newContext({ viewport: { width: 1280, height: 820 } })
  await dev2.clock.install()
  const d2 = await newPage(dev2)
  await d2.goto(APP)
  await d2.getByRole('button', { name: 'Sign in' }).click()
  await d2.getByRole('button', { name: 'Continue' }).click()
  await d2.getByLabel('Secret Key').fill(secretKey)
  await d2.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await d2.getByRole('button', { name: 'Sign in' }).click()
  await d2.locator('.row', { hasText: 'Saved across origins' }).click()
  await d2.locator('.item h2', { hasText: 'Saved across origins' }).waitFor()
  await cross.getByRole('button', { name: 'Edit', exact: true }).click()
  await cross.locator('form.editor').getByLabel('Username', { exact: true }).fill('changed-elsewhere')
  await saved(cross)
  await cross.locator('.item', { hasText: 'changed-elsewhere' }).waitFor()
  await d2.clock.fastForward('05:01')
  await d2.locator('.item', { hasText: 'changed-elsewhere' }).waitFor()
  check(true, 'a sync redraws the item that’s open when another device changed it')
  await d2.getByRole('button', { name: 'Edit', exact: true }).click()
  await d2.locator('form.editor').getByLabel('Title').fill('Saved across origins, renamed')
  await saved(d2)
  await d2.locator('.item h2', { hasText: 'renamed' }).waitFor()
  check(await d2.locator('.item', { hasText: 'changed-elsewhere' }).isVisible(), 'editing after a sync keeps the other device’s change')
  // Changed on another device while the editor is open: Save asks before writing over that change.
  check(!d2.dialogs.length, 'a save with nothing changed underneath asks nothing')
  await d2.getByRole('button', { name: 'Edit', exact: true }).click()
  await cross.clock.fastForward('05:01') // its copy catches up with the rename first, so its own change wins
  await cross.locator('.item h2', { hasText: 'renamed' }).waitFor()
  await cross.getByRole('button', { name: 'Edit', exact: true }).click()
  await cross.locator('form.editor').getByLabel('Title').fill('Changed again')
  await saved(cross)
  await cross.locator('.item h2', { hasText: 'Changed again' }).waitFor()
  await d2.clock.fastForward('05:01')
  await d2.locator('.row', { hasText: 'Changed again' }).waitFor() // the list behind the editor synced
  await d2.locator('form.editor').getByLabel('Username', { exact: true }).fill('from-the-editor')
  await d2.getByRole('button', { name: 'Save' }).click()
  await d2.locator('.item', { hasText: 'from-the-editor' }).waitFor()
  check(d2.dialogs.some((m) => m.includes('changed on another device')), 'saving an item another device changed under the editor asks first')

  // ---------- Your own item templates (UI.md "Add / edit") ----------
  const sheet = (p) => p.locator('dialog[open]').last()
  // From the card: its fields, never what's in them, and still a card.
  await cross.locator('.row', { hasText: 'Visa' }).click()
  await cross.locator('.item h2', { hasText: 'Visa' }).waitFor()
  await cross.getByRole('button', { name: 'Save as template' }).click()
  check(await sheet(cross).getByText('Items made from it are of the kind Payment Card.').isVisible(), 'a template from a card says its items are cards')
  check(!(await sheet(cross).evaluate((d) => [...d.querySelectorAll('input')].some((i) => i.value.includes('4111')))), 'and has none of its values')
  await sheet(cross).getByLabel('Name', { exact: true }).fill('Corporate card')
  await sheet(cross).getByRole('button', { name: 'Save' }).click()
  await cross.getByText('Saved', { exact: true }).waitFor()
  await cross.getByRole('button', { name: 'New item', exact: true }).click()
  const ced = cross.locator('form.editor')
  await ced.locator('select').first().selectOption({ label: 'Corporate card' })
  check((await ced.getByRole('textbox', { name: 'Number', exact: true }).inputValue()) === '', 'a template is among the kinds of a new item, and its items start empty')
  // From scratch, with a picture, a section and a hidden field: a kind of its own, named as it was typed. `Login` is taken.
  await ced.getByRole('button', { name: 'Your templates' }).click()
  await sheet(cross).getByRole('button', { name: 'New template' }).click()
  await sheet(cross).getByLabel('Name', { exact: true }).fill('Login')
  await sheet(cross).getByRole('radio', { name: 'Plane' }).check({ force: true })
  await sheet(cross).getByLabel('Section name').fill('Flight')
  await sheet(cross).getByLabel('Field name').fill('Gate')
  await sheet(cross).getByRole('button', { name: 'Add field' }).click()
  await sheet(cross).getByLabel('Field name').last().fill('Lounge PIN')
  await sheet(cross).getByLabel('Type', { exact: true }).last().selectOption('concealed')
  await shot(cross, '05-template')
  await sheet(cross).getByRole('button', { name: 'Save' }).click()
  await sheet(cross).getByText('a built-in kind of item has that name').waitFor()
  await sheet(cross).getByLabel('Name', { exact: true }).fill('<b>Passes</b>')
  await sheet(cross).getByRole('button', { name: 'Save' }).click()
  await sheet(cross).getByRole('button', { name: /^<b>Passes<\/b>/ }).waitFor()
  await shot(cross, '05-templates')
  await sheet(cross).getByRole('button', { name: /^<b>Passes<\/b>/ }).click()
  await ced.getByLabel('Title').fill('Rome')
  await ced.getByRole('textbox', { name: 'Gate', exact: true }).fill('B12')
  await shot(cross, '05-from-template')
  await cross.getByRole('button', { name: 'Save' }).click()
  await cross.locator('.item h2', { hasText: 'Rome' }).waitFor()
  check(await cross.locator('.item-head .muted', { hasText: '<b>Passes</b>' }).isVisible(), 'an item from it is of that kind, its name shown as text')
  // Offered on another device, which deletes it: the item stays as it is.
  await d2.clock.fastForward('05:01')
  await d2.locator('.row', { hasText: 'Rome' }).click()
  await d2.locator('.item-head .muted', { hasText: '<b>Passes</b>' }).waitFor()
  await d2.locator('.item').getByText('B12').waitFor()
  await d2.locator('.side .nav', { hasText: 'Categories' }).click()
  await d2.locator('.side .nav', { hasText: '<b>Passes</b>' }).waitFor()
  await d2.getByRole('button', { name: 'New item', exact: true }).click()
  await d2.locator('form.editor').getByRole('button', { name: 'Your templates' }).click()
  await sheet(d2).getByRole('button', { name: 'Delete <b>Passes</b>' }).click()
  await sheet(d2).getByRole('button', { name: /^<b>Passes/ }).waitFor({ state: 'detached' })
  check(d2.dialogs.some((m) => m.startsWith('Delete the template <b>Passes</b>?')) && (await sheet(d2).getByRole('button', { name: /^Corporate card/ }).isVisible()), 'a template made in one browser is there in another, and deleting it asks first')
  await sheet(d2).getByRole('button', { name: 'Done' }).click()
  await d2.locator('form.editor select').first().getByRole('option', { name: '<b>Passes</b>' }).waitFor({ state: 'detached' })
  await d2.getByRole('button', { name: 'Cancel' }).click()
  await cross.clock.fastForward('05:01')
  await cross.locator('.row', { hasText: 'Rome' }).click()
  await cross.locator('.item').getByText('B12').waitFor()
  await cross.getByRole('button', { name: 'New item', exact: true }).click()
  await ced.locator('select').first().getByRole('option', { name: 'Corporate card' }).waitFor({ state: 'attached' })
  // An editor lists what's here as it opens: on a slow machine the sync brings the deletion only after that.
  for (let i = 0; i < 20 && (await ced.locator('select').first().getByRole('option', { name: '<b>Passes</b>' }).count()); i++) {
    await cross.getByRole('button', { name: 'Cancel' }).click()
    await cross.waitForTimeout(500)
    await cross.getByRole('button', { name: 'New item', exact: true }).click()
    await ced.locator('select').first().getByRole('option', { name: 'Corporate card' }).waitFor({ state: 'attached' })
  }
  check(!(await ced.locator('select').first().getByRole('option', { name: '<b>Passes</b>' }).count()), 'deleted here too, and the item made from it stays')
  await cross.getByRole('button', { name: 'Cancel' }).click()
  await dev2.close()

  // Idle lock: nothing but time passes (10 minutes by default), and the timer locks it.
  const logout = cross.waitForResponse((r) => r.url().endsWith('/v1/logout'))
  await cross.clock.fastForward('10:30')
  await cross.getByRole('heading', { name: 'Unlock Plaintext' }).waitFor()
  check(true, 'Plaintext locks by itself when left alone')
  check((await logout).status() === 204, 'locking ends the session on the server, across origins (a request that outlives the tab)')
  // Back to the real time: the server refuses a sign-in from a clock that's off.
  await cross.clock.setSystemTime(Date.now())
  await cross.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await cross.getByRole('button', { name: 'Unlock' }).click()
  await cross.locator('.row', { hasText: 'Saved across origins' }).click()
  await cross.locator('.otp').waitFor()
  // An upload holds off the idle lock only while the page is awake: one still going when the computer
  // sleeps (no timer runs, so the clock just jumps) locks as soon as the page comes back.
  let freeUpload
  const heldUpload = new Promise((r) => (freeUpload = r))
  const onSleepFile = async (r) => (r.request().method() === 'PUT' ? (await heldUpload, r.abort().catch(() => {})) : r.continue())
  await cross.route(`${server}/v1/vaults/*/files/*`, onSleepFile)
  // Picked in the page itself: DevTools keeps a file input it fills alive, and with it the page the lock took away.
  await cross.locator('.item input[type=file]').evaluate((i) => {
    const d = new DataTransfer()
    d.items.add(new File(['paid in full'], 'receipt.txt'))
    i.files = d.files
    i.dispatchEvent(new Event('change'))
  })
  await cross.getByText('Attaching receipt.txt…').waitFor()
  await cross.clock.setSystemTime(Date.now() + 11 * 60_000)
  await cross.evaluate(() => document.dispatchEvent(new Event('visibilitychange')))
  await cross.getByRole('heading', { name: 'Unlock Plaintext' }).waitFor({ timeout: 5000 })
  check(true, 'an upload running across a sleep doesn’t keep Plaintext unlocked')
  freeUpload()
  await cross.unroute(`${server}/v1/vaults/*/files/*`, onSleepFile)
  await cross.clock.setSystemTime(Date.now())
  await cross.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await cross.getByRole('button', { name: 'Unlock' }).click()
  await cross.locator('.row', { hasText: 'Saved across origins' }).click()
  await cross.locator('.otp').waitFor()
  // A tab that slept, so no timer ran: the first touch locks instead of counting as use. The last thing
  // this browser does, since its clock is off from here on.
  await cross.clock.setSystemTime(Date.now() + 11 * 60_000)
  // A plain click: Playwright would retry one whose row went away with the lock.
  const box = await cross.locator('.row', { hasText: 'Visa' }).boundingBox()
  await cross.mouse.click(box.x + box.width / 2, box.y + box.height / 2)
  await cross.getByRole('heading', { name: 'Unlock Plaintext' }).waitFor()
  check(!(await cross.locator('.item h2').count()), 'after a sleep, the first touch locks rather than opening anything')
  // Chrome itself keeps the node last pressed (the row the lock took away) until the next click.
  await cross.mouse.click(5, 5)
  await cross.waitForTimeout(300)
  if (CHROME) check((await liveElements(cross, 'Saved across origins')) === 0, 'nothing the vault showed outlives the lock, even detached')
  await away.close()

  // ---------- The Emergency Kit stays until it's saved ----------
  // A fresh server, so its first account needs no invite.
  const kitCtx = await browser.newContext({ viewport: { width: 1280, height: 820 }, ...(CHROME && { permissions: ['clipboard-read', 'clipboard-write'] }) })
  await kitCtx.clock.install()
  const kp = await newPage(kitCtx)
  await kp.goto(`${elsewhere}/app/`)
  await kp.getByRole('button', { name: 'Create account' }).click()
  await kp.getByRole('button', { name: 'Continue' }).click()
  await kp.getByLabel('Username', { exact: true }).fill('dana')
  await kp.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await kp.getByRole('button', { name: 'Create account' }).click()
  await kp.getByText('also in a login in your Account vault').waitFor()
  const danaKey = (await kp.locator('.secret-key').textContent()).trim()
  // A copied kit may be the only copy of the Secret Key: neither the 90 s clear nor locking wipes it.
  if (CHROME) await kp.getByRole('button', { name: 'Copy as text' }).click()
  // Left alone far past the lock time, timers and a touch: the account locks, but the kit stays.
  await kp.clock.fastForward('11:00')
  await kp.waitForTimeout(500)
  await kp.locator('.kit').click()
  check(await kp.getByRole('heading', { name: 'Save your Emergency Kit' }).isVisible(), 'idling never takes the Emergency Kit away before it’s saved')
  if (CHROME) check((await kp.evaluate(() => navigator.clipboard.readText())).includes('Secret Key: A1-'), 'a copied kit stays on the clipboard past the clear time and the lock')
  await kp.evaluate(() => (window.print = () => {}))
  await kp.getByRole('button', { name: 'Print or save as PDF' }).click()
  await kp.getByRole('button', { name: 'I’ve saved it' }).click()
  await kp.getByRole('heading', { name: 'Unlock Plaintext' }).waitFor()
  check(true, 'once it’s saved, the account it was left on is locked')
  await kitCtx.close()

  // ---------- Account settings ----------
  // On the other origin, which reaches both servers: alice's (the main one) and dana's (its own).
  const NEW_PASSWORD = 'a brand new horse battery staple'
  const acc = await browser.newContext({ viewport: { width: 1280, height: 820 }, ...(CHROME && { permissions: ['clipboard-read', 'clipboard-write'] }) })
  const ap = await newPage(acc)
  await ap.goto(`${elsewhere}/app/`)
  await ap.getByRole('button', { name: 'Sign in' }).click()
  // This server is dana's: the code names alice's, and wins.
  await ap.getByRole('button', { name: 'Continue' }).click()
  await ap.getByRole('button', { name: 'Scan your Emergency Kit or another device' }).click()
  await ap.getByLabel('Or paste the code').fill('not a code')
  await ap.getByRole('button', { name: 'Continue' }).last().click()
  await ap.getByText('That isn’t a Plaintext sign-in code').waitFor()
  check(true, 'a pasted text that isn’t a sign-in code is refused')
  await ap.getByRole('button', { name: 'Scan your Emergency Kit or another device' }).click()
  await ap.getByLabel('Or paste the code').fill(`plaintext:device:alice:${secretKey}:${server}`)
  await ap.getByRole('button', { name: 'Continue' }).last().click()
  await ap.getByText('The code is for alice').waitFor()
  check((await ap.getByLabel('Secret Key').inputValue()) === secretKey && (await ap.getByText(`on ${HOST}`).isVisible()), 'a pasted sign-in code fills the Secret Key and picks its server')
  await ap.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await ap.getByRole('button', { name: 'Sign in' }).click()
  await ap.locator('.row', { hasText: 'Visa' }).waitFor()
  // dana too, with the same password, on this origin's own server.
  await ap.getByRole('button', { name: 'Settings' }).click()
  await ap.getByRole('button', { name: 'Add account' }).click()
  await ap.getByRole('button', { name: 'Sign in' }).click()
  await ap.getByRole('button', { name: 'Continue' }).click()
  await ap.getByLabel('Secret Key').fill(danaKey)
  await ap.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await ap.getByRole('button', { name: 'Sign in' }).click()

  // Add a device: the code, behind the password, read back from a picture on a phone.
  await ap.getByRole('button', { name: /^alice on/ }).click()
  await ap.getByRole('button', { name: 'Show the code' }).click()
  await ap.getByLabel('Password for alice').fill('wrong password')
  await ap.getByRole('button', { name: 'Continue' }).click()
  await ap.getByText(/not this account.s password/).waitFor()
  check(true, 'the sign-in code needs the account’s password')
  await ap.getByLabel('Password for alice').fill(PASSWORD)
  await ap.getByRole('button', { name: 'Continue' }).click()
  const code = ap.locator('.device-code svg.qr')
  await code.waitFor()
  await shot(ap, '09-add-a-device')
  await qrShot(code, `${shots}/code.png`)
  const ph = await browser.newContext({ viewport: { width: 390, height: 844 }, colorScheme: 'dark', isMobile: CHROME, hasTouch: true })
  const pp = await newPage(ph)
  await pp.goto(`${elsewhere}/app/`)
  await pp.getByRole('button', { name: 'Sign in' }).click()
  await pp.getByRole('button', { name: 'Continue' }).click()
  await pp.getByRole('button', { name: 'Scan your Emergency Kit or another device' }).click()
  await shot(pp, '10-phone-scan-dark')
  await pp.locator('dialog input[type=file]').setInputFiles(`${shots}/code.png`)
  await pp.getByText('The code is for alice').waitFor()
  check(true, 'a picture of the code signs a phone in, in the account’s name')
  await pp.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await pp.getByRole('button', { name: 'Sign in' }).click()
  await pp.locator('.row', { hasText: 'Visa' }).waitFor()
  await ap.getByRole('button', { name: 'Hide it now' }).click()
  check(!(await code.count()), 'Hide it now takes the code away')
  // The other way round: a new device shows its code, and this one scans it with the camera (a stand-in stream of
  // the code's picture) and, once the password checks, sends it alice's username and Secret Key.
  const nctx = await browser.newContext({ viewport: { width: 1280, height: 820 } })
  const nd = await newPage(nctx)
  await nd.goto(APP)
  await nd.getByRole('button', { name: 'Sign in' }).click()
  await nd.getByRole('button', { name: 'Continue' }).click()
  await nd.getByRole('button', { name: 'Show a code to scan' }).click()
  const pairQr = nd.getByRole('img', { name: 'Sign-in code for your phone' })
  await pairQr.waitFor()
  await qrShot(pairQr, `${shots}/pair.png`)
  await camera(ap, `${shots}/pair.png`)
  await ap.getByRole('button', { name: 'Scan a code on the new device' }).click()
  await ap.getByLabel('Or paste the code').fill(`plaintext:device:alice:${secretKey}:${server}`)
  await ap.getByRole('button', { name: 'Continue' }).last().click()
  await ap.getByText('That isn’t a code from a new device.').waitFor()
  check(true, 'Add a device refuses a code that isn’t a new device’s')
  await ap.getByRole('button', { name: 'Scan a code on the new device' }).click()
  await ap.getByRole('button', { name: 'Use the camera' }).click()
  await ap.getByRole('heading', { name: /^Sign in Web app in \w+ as alice\?$/ }).waitFor()
  check(await ap.getByText('Only do this for a code on a screen in front of you.').isVisible(), 'scanning a new device’s code names it and warns before anything is sent')
  await shot(ap, '09b-answer-a-code')
  await ap.getByLabel('Password for alice').fill('wrong password')
  await ap.getByRole('button', { name: 'Sign it in' }).click()
  await ap.getByText(/not this account.s password/).waitFor()
  check(+sql('SELECT count(*) FROM pairings WHERE sealed IS NOT NULL').toString() === 0, 'a wrong password sends the new device nothing')
  await ap.getByLabel('Password for alice').fill(PASSWORD)
  await ap.getByRole('button', { name: 'Sign it in' }).click()
  await ap.getByText(/is signing in: type your password there/).waitFor()
  await nd.getByText('The code is for alice').waitFor()
  check((await nd.getByLabel('Secret Key').inputValue()) === secretKey, 'the new device gets alice’s Secret Key from a camera scan in Settings')
  await nd.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await nd.getByRole('button', { name: 'Sign in' }).click()
  await nd.locator('.row', { hasText: 'Visa' }).waitFor()
  check(true, 'and signs in with the password')

  // Devices: this browser, the phone and the rest; signing the others out leaves only this one.
  await ap.getByRole('button', { name: 'Back to Settings' }).click()
  await ap.getByRole('button', { name: /^alice on/ }).click()
  await ap.getByText('This browser').waitFor()
  check((await ap.locator('.devices li').count()) === sessions(), 'Devices lists the account’s sessions')
  await shot(ap, '11-account')
  while (await ap.locator('.devices button', { hasText: 'Sign out' }).count()) {
    const n = await ap.locator('.devices li').count()
    await ap.locator('.devices button', { hasText: 'Sign out' }).first().click()
    await ap.waitForFunction((n) => document.querySelectorAll('.devices li').length === n - 1, n)
  }
  check(sessions() === 1, 'signing out the other devices ends their sessions on the server')
  await ph.close()
  await nctx.close()

  // Changing the password: the current one first, then the reminder about the saved login.
  await ap.getByRole('button', { name: 'Change password' }).click()
  const cp = ap.locator('dialog[open]')
  await cp.getByLabel('Current password').fill('wrong password')
  await cp.getByLabel('New password').fill(NEW_PASSWORD)
  await cp.getByRole('button', { name: 'Change password' }).click()
  await cp.getByText(/not this account.s password/).waitFor()
  check(true, 'a wrong current password changes nothing')
  await cp.getByLabel('Current password').fill(PASSWORD)
  await cp.getByRole('button', { name: 'Change password' }).click()
  await ap.getByText('update its password there too').waitFor()
  check(true, 'after a change, Plaintext says to update the saved login')

  // The Emergency Kit again, with the new password.
  await ap.getByRole('button', { name: 'Emergency Kit', exact: true }).click()
  await ap.getByLabel('Password for alice').fill(NEW_PASSWORD)
  await ap.getByRole('button', { name: 'Continue' }).click()
  await ap.locator('dialog[open] .secret-key').waitFor()
  check((await ap.locator('dialog[open] .secret-key').textContent()).trim() === secretKey && (await ap.locator('dialog[open] .kit svg.qr').count()) === 1, 'the Emergency Kit shows again, with its sign-in code')
  await shot(ap, '12-kit-again')
  await ap.getByRole('button', { name: 'Done' }).click()

  // History, and moving an item to the other account's vault.
  await ap.getByRole('button', { name: 'All items' }).click()
  await ap.locator('.row', { hasText: 'Visa' }).first().click()
  await ap.getByRole('button', { name: 'Edit', exact: true }).click()
  await ap.locator('form.editor').getByLabel('Title').fill('Visa renamed')
  await ap.getByRole('button', { name: 'Save' }).click()
  await ap.locator('.item h2', { hasText: 'Visa renamed' }).waitFor()
  // History (UI.md "Item detail"): what each save changed; an earlier version opens read-only in the item's place, Escape
  // goes back to its row, and Restore… asks first.
  const saves = ap.locator('.saves')
  check((await saves.locator('li').first().textContent()).includes('Renamed from “Visa”') && (await ap.getByText('Plaintext keeps the last 10 versions.').isVisible()), 'History says what the newest save changed')
  await saves.locator('.history-row').first().click()
  await ap.getByText(/^Version from /).waitFor()
  check((await ap.locator('.item h2').textContent()) === 'Visa' && !(await ap.getByRole('button', { name: 'Edit', exact: true }).count()), 'an earlier version opens read-only in the item’s place')
  check(/^\d{3} \d{3}$/.test((await ap.locator('.item .otp').first().textContent()).trim()), 'with the current code of its one-time code field')
  await shot(ap, '12b-version')
  await ap.keyboard.press('Escape')
  await ap.locator('.item h2', { hasText: 'Visa renamed' }).waitFor()
  check(await ap.evaluate(() => document.activeElement?.matches('.history-row')), 'Escape goes back to the item, to the row it came from')
  await saves.locator('.history-row').first().click()
  await ap.getByRole('button', { name: 'Restore…' }).click()
  await ap.locator('dialog[open]', { hasText: 'What it is now stays in its history.' }).getByRole('button', { name: 'Restore', exact: true }).click()
  await ap.locator('.item h2', { hasText: /^Visa$/ }).waitFor()
  check((await saves.locator('li').first().textContent()).includes('Renamed from “Visa renamed”'), 'an earlier version comes back, and the one it replaced is kept')

  // Passkeys on an item (a Bitwarden import's): listed, with how many couldn't be read, and one deleted after asking.
  await ap.getByRole('button', { name: 'Settings' }).click()
  await ap.getByRole('button', { name: 'Import…' }).click()
  const bw = ap.locator('dialog[open]', { has: ap.getByRole('heading', { name: 'Import' }) })
  await bw.getByLabel('From').selectOption('bitwarden')
  await bw.getByLabel('Account', { exact: true }).selectOption({ label: `alice on ${HOST}` })
  const keyed = { type: 1, name: 'Keyed', login: { username: 'erin', fido2Credentials: [{ credentialId: 'b64.AQID', keyValue: 'MIGHAgEA', rpId: 'keys.example', userName: 'erin', userHandle: 'ZXJpbg', creationDate: '2026-01-02T03:04:05Z' }, { credentialId: 'not-an-id', keyValue: 'MIGHAgEA', rpId: 'odd.example' }] } }
  const keysFile = ap.waitForEvent('filechooser')
  await bw.getByRole('button', { name: 'Choose file…' }).click()
  await (await keysFile).setFiles({ name: 'keys.json', mimeType: 'application/json', buffer: Buffer.from(JSON.stringify({ items: [keyed] })) })
  await bw.getByLabel('Into').selectOption({ label: 'Personal' })
  await bw.getByRole('button', { name: 'Import into Personal' }).click()
  await bw.getByText('Imported 1 item.').waitFor()
  await bw.getByRole('button', { name: 'Done' }).click()
  await ap.getByRole('button', { name: 'All items' }).click()
  await ap.locator('.row', { hasText: 'Keyed' }).click()
  const keys = ap.locator('.field-view', { has: ap.locator('#passkeys-label') })
  await keys.getByText('keys.example').waitFor()
  check((await keys.textContent()).includes('erin') && (await keys.getByText("1 passkey couldn't be imported.").isVisible()), 'an item lists its passkeys, and the one an import couldn’t read')
  await keys.getByRole('button', { name: 'Delete the passkey for keys.example' }).click()
  await ap.locator('dialog[open]', { hasText: 'This can\'t be undone.' }).getByRole('button', { name: 'Delete', exact: true }).click()
  await ap.locator('#toast', { hasText: 'Passkey deleted' }).waitFor()
  await keys.getByText('keys.example').waitFor({ state: 'detached' })
  check(true, 'a passkey is deleted after asking')
  // Gone again, so the rest sees alice's items as before.
  await ap.getByRole('button', { name: 'Delete', exact: true }).click()
  await ap.getByRole('button', { name: 'Recently Deleted' }).click()
  await ap.locator('.row', { hasText: 'Keyed' }).click()
  await ap.getByRole('button', { name: 'Delete for good' }).click()
  await ap.locator('.row', { hasText: 'Keyed' }).waitFor({ state: 'detached' })
  await ap.getByRole('button', { name: 'All items' }).click()
  await ap.locator('.row', { hasText: 'Visa' }).first().click()
  await ap.locator('.item h2', { hasText: /^Visa$/ }).waitFor()
  await ap.getByRole('button', { name: 'Move', exact: true }).click()
  await shot(ap, '13-move')
  // dana's Personal, not the Account vault her signup made beside it.
  await ap.locator('dialog[open] .target', { hasText: `dana on ${new URL(elsewhere).host}` }).filter({ hasText: 'Personal' }).click()
  await ap.getByText('Moved to').waitFor()
  check((await ap.locator('.item p.muted').textContent()).startsWith('Personal') && (await ap.locator('.row', { hasText: 'Visa' }).count()) === 1, 'an item moves to another account’s vault, once')
  check((await fetched(ap, 'receipt.txt')).toString() === 'paid in full', 'a moved item’s attachment comes along')

  // Selecting many (UI.md "Selecting many"): ⌘-click (Ctrl elsewhere), Shift+↓, ⌘A and Escape; two dragged onto dana's
  // vault through the batched move, and back to alice's with Move to vault…; then deleted together, with one undo.
  const mod = (await ap.evaluate(() => /^Mac|iPhone|iPad/.test(navigator.platform))) ? 'Meta' : 'Control'
  const picked = () => ap.locator('.list .row[aria-selected=true]').count()
  const two = async () => {
    await ap.locator('.row', { hasText: 'Forum' }).click()
    await ap.locator('.row', { hasText: 'Shop' }).click({ modifiers: [mod] })
    await ap.locator('.detail h2', { hasText: '2 items selected' }).waitFor()
  }
  await ap.getByRole('button', { name: 'All items' }).click()
  await two()
  check((await picked()) === 2 && (await ap.locator('.list').getAttribute('aria-multiselectable')) === 'true', 'a modifier-click adds a second item, and the pane says how many')
  await shot(ap, '13-many')
  await ap.locator('.row', { hasText: 'Forum' }).click()
  const last = await ap.evaluate(() => [...document.querySelectorAll('.list .row')].at(-1).textContent.includes('Forum'))
  await ap.keyboard.press(last ? 'Shift+ArrowUp' : 'Shift+ArrowDown')
  await ap.locator('.detail h2', { hasText: '2 items selected' }).waitFor()
  await ap.keyboard.press(`${mod}+a`)
  await ap.waitForFunction(() => document.querySelectorAll('.list .row[aria-selected=true]').length === document.querySelectorAll('.list .row').length)
  await ap.keyboard.press('Escape')
  await ap.waitForFunction(() => document.querySelectorAll('.list .row[aria-selected=true]').length === 1)
  check(true, 'Shift+↓ and ⌘A (Ctrl+A) select more, and Escape goes back to one')
  const danaVault = ap.getByRole('group', { name: `dana on ${new URL(elsewhere).host}` }).locator('.nav', { hasText: 'Personal' })
  await two()
  // Playwright drives HTML drag and drop reliably in Chrome; the others move through the same batch with Move to vault….
  if (CHROME) await ap.locator('.row', { hasText: 'Shop' }).dragTo(danaVault)
  else {
    await ap.locator('.detail').getByRole('button', { name: 'Move to vault…' }).click()
    await ap.locator('dialog[open] .target', { hasText: `dana on ${new URL(elsewhere).host}` }).filter({ hasText: 'Personal' }).click()
  }
  await ap.locator('dialog[open]').getByText('Moved 2 items to Personal.').waitFor()
  await ap.locator('dialog[open]').getByRole('button', { name: 'Done' }).click()
  await danaVault.click()
  await ap.locator('.row', { hasText: 'Forum' }).waitFor()
  check((await ap.locator('.row', { hasText: 'Forum' }).count()) + (await ap.locator('.row', { hasText: 'Shop' }).count()) === 2, 'two items dragged onto another account’s vault move there at once')
  await ap.getByRole('button', { name: 'All items' }).click()
  await two()
  await ap.locator('.detail').getByRole('button', { name: 'Move to vault…' }).click()
  await ap.locator('dialog[open] .target', { hasText: `alice on ${HOST}` }).filter({ hasText: 'Personal' }).click()
  await ap.locator('dialog[open]').getByText('Moved 2 items to Personal.').waitFor()
  await ap.locator('dialog[open]').getByRole('button', { name: 'Done' }).click()
  await two()
  await ap.locator('.detail').getByRole('button', { name: 'Delete', exact: true }).click()
  await ap.getByText('Moved 2 items to Recently Deleted').waitFor()
  check(!(await ap.locator('.row', { hasText: 'Forum' }).count()) && !(await ap.locator('.row', { hasText: 'Shop' }).count()), 'Delete takes the selection to Recently Deleted at once')
  await ap.getByRole('button', { name: 'Undo' }).click()
  await ap.locator('.row', { hasText: 'Shop' }).waitFor()
  check((await ap.locator('.row', { hasText: 'Forum' }).count()) === 1, 'one undo brings them all back')
  // A finger across a row: toward the start of the line, its actions.
  await ap.locator('.row', { hasText: 'Forum' }).evaluate((r) => r.scrollIntoView({ block: 'center' })) // out from under the setup card
  const swiped = await ap.locator('.row', { hasText: 'Forum' }).boundingBox()
  await ap.evaluate(({ x, y, w }) => {
    const row = document.elementFromPoint(x, y).closest('.row')
    const at = (type, cx) => row.dispatchEvent(new PointerEvent(type, { pointerType: 'touch', pointerId: 9, clientX: cx, clientY: y, bubbles: true }))
    at('pointerdown', x)
    for (let i = 1; i <= 4; i++) at('pointermove', x - (w * 0.6 * i) / 4)
    at('pointerup', x - w * 0.6)
  }, { x: swiped.x + swiped.width * 0.8, y: swiped.y + swiped.height / 2, w: swiped.width })
  await ap.locator('dialog[open]').getByRole('button', { name: 'Archive' }).waitFor()
  check(await ap.locator('dialog[open]').getByRole('button', { name: 'Delete' }).isVisible(), 'a swipe opens the row’s Favorite, Archive and Delete')
  await ap.locator('dialog[open]').getByRole('button', { name: 'Cancel' }).click()

  // Merge… (UI.md "Merging"): off for a login and a card, with why; then two accounts' logins made into one, which
  // stays where it was, the other in Recently Deleted.
  await ap.locator('.row', { hasText: 'Shop' }).click()
  await ap.getByRole('button', { name: 'Move', exact: true }).click()
  await ap.locator('dialog[open] .target', { hasText: `dana on ${new URL(elsewhere).host}` }).filter({ hasText: 'Personal' }).click()
  await ap.getByText('Moved to').waitFor()
  await ap.locator('.row', { hasText: 'Shop' }).click()
  await ap.locator('.row', { hasText: 'Visa' }).click({ modifiers: [mod] })
  const mergeButton = ap.locator('.detail').getByRole('button', { name: 'Merge…' })
  check((await mergeButton.isDisabled()) && (await ap.locator('.detail').getByText('Only items of the same type can be merged.').isVisible()), 'Merge… is off for a login and a card, and says why')
  await two()
  await mergeButton.click()
  const joining = ap.getByRole('dialog', { name: 'Merge 2 items into one?' })
  check(await joining.locator('.choice', { hasText: 'Shop' }).getByText(`Personal · dana on ${new URL(elsewhere).host}`).isVisible(), 'each item to merge says its vault and account')
  // The other's own vault can't be reached at the end: it stays, and a sheet says so until it's closed.
  await ap.route(`${server}/v1/vaults/*`, (r) => (r.request().method() === 'PUT' ? r.abort() : r.continue()))
  await joining.getByRole('radio', { name: 'Shop' }).check()
  await joining.getByRole('button', { name: 'Merge', exact: true }).click()
  const stayed = ap.getByRole('dialog', { name: 'Merged into Shop' })
  await stayed.getByText('1 item stayed where it was: Forum:').waitFor()
  await ap.locator('.item h2', { hasText: 'Shop' }).waitFor()
  check((await ap.locator('.row', { hasText: 'Forum' }).count()) === 1, 'an item that couldn’t go stays, and is named')
  await stayed.getByRole('button', { name: 'Done' }).click()
  await ap.unroute(`${server}/v1/vaults/*`)
  await two()
  await mergeButton.click()
  await joining.getByRole('radio', { name: 'Shop' }).check()
  await shot(ap, '13-merge')
  await joining.getByRole('button', { name: 'Merge', exact: true }).click()
  await ap.locator('#toast', { hasText: 'Merged into Shop' }).waitFor()
  await ap.locator('.item h2', { hasText: 'Shop' }).waitFor()
  check(!(await ap.locator('.row', { hasText: 'Forum' }).count()) && (await ap.locator('.row', { hasText: 'Shop' }).count()) === 1, 'two accounts’ items merge into the one kept')
  await ap.getByRole('button', { name: 'Recently Deleted' }).click()
  await ap.locator('.row', { hasText: 'Forum' }).waitFor()
  check(true, 'the other is in Recently Deleted')
  await ap.getByRole('button', { name: 'All items' }).click()

  // Only alice has the new password: unlocked with it, dana is a heading with Unlock, which opens her alone, on her page.
  // The 5-minute sync, to run by hand below (a fake clock would keep what the lock drops alive).
  await ap.evaluate(() => {
    const every = window.setInterval
    window.setInterval = (f, ms, ...a) => (ms === 5 * 60_000 && (window.sync5 = f), every(f, ms, ...a))
  })
  await ap.getByRole('button', { name: 'Lock', exact: true }).click()
  await ap.getByLabel('Password', { exact: true }).fill(NEW_PASSWORD)
  await ap.getByRole('button', { name: 'Unlock' }).click()
  await ap.locator('.row').first().waitFor()
  const dana = ap.getByRole('group', { name: /^dana on/ })
  check((await dana.getByRole('button').count()) === 2 && (await dana.getByText('Locked').isVisible()) && (await ap.getByRole('group', { name: /^alice on/ }).getByRole('button', { name: 'New vault for alice' }).isVisible()), 'a locked account shows in the sidebar with only Unlock, beside the open one')
  await dana.getByRole('button', { name: /^Unlock/ }).click()
  check(await ap.locator('.unlock-one').getByLabel('Password', { exact: true }).evaluate((x) => x === document.activeElement), 'Unlock goes to the password on the account’s page')
  await shot(ap, '13b-locked-account')
  await ap.locator('.unlock-one').getByLabel('Password', { exact: true }).fill(NEW_PASSWORD)
  await ap.locator('.unlock-one').getByRole('button', { name: 'Unlock' }).click()
  await ap.locator('.unlock-one .error:not(:empty)').waitFor()
  check((await ap.getByRole('group', { name: /^alice on/ }).getByRole('button', { name: /^Personal/ }).count()) === 1, 'a wrong password there leaves the open account open')
  // A sync meanwhile leaves the half-typed password alone.
  await ap.locator('.unlock-one').getByLabel('Password', { exact: true }).fill('half')
  const pulled = ap.waitForResponse((r) => r.url().includes('/v1/'))
  await ap.evaluate(() => void window.sync5())
  await pulled
  await ap.waitForTimeout(1500)
  check((await ap.locator('.unlock-one').getByLabel('Password', { exact: true }).inputValue()) === 'half', 'a sync keeps the password being typed there')
  await ap.locator('.unlock-one').getByLabel('Password', { exact: true }).fill(PASSWORD)
  await ap.locator('.unlock-one').getByRole('button', { name: 'Unlock' }).click()

  await dana.getByRole('button', { name: /^Personal/ }).waitFor()
  check(true, 'the right one opens it, with its vaults in the sidebar')

  // Signed out of while its unlock waits for the server: it stays closed, and the session that made ends.
  await ap.getByRole('button', { name: 'Lock', exact: true }).click()
  await ap.getByLabel('Password', { exact: true }).fill(NEW_PASSWORD)
  await ap.getByRole('button', { name: 'Unlock' }).click()
  await dana.getByRole('button', { name: /^Unlock/ }).click()
  const answer = Promise.withResolvers()
  await ap.route(`${elsewhere}/v1/login`, async (r) => (await answer.promise, r.continue()))
  const asking = ap.waitForRequest(`${elsewhere}/v1/login`)
  await ap.locator('.unlock-one').getByLabel('Password', { exact: true }).fill(PASSWORD)
  await ap.locator('.unlock-one').getByRole('button', { name: 'Unlock' }).click()
  await asking
  await ap.getByRole('button', { name: 'Sign out of this account' }).click()
  await dana.waitFor({ state: 'detached' })
  const over = ap.waitForResponse((r) => r.url() === `${elsewhere}/v1/logout` && r.request().method() === 'POST')
  answer.resolve()
  check((await over).ok(), 'an unlock still running when its account is signed out of ends the session it made')
  await ap.unroute(`${elsewhere}/v1/login`)
  await ap.getByRole('button', { name: 'All items' }).click()
  await ap.locator('.row').first().waitFor()
  check(!(await dana.count()) && (await ap.locator('.row', { hasText: 'Visa' }).count()) === 0, 'and the account stays closed')
  await ap.getByRole('button', { name: 'Settings' }).click()
  await ap.getByRole('button', { name: 'Add account' }).click()
  await ap.getByRole('button', { name: 'Sign in' }).click()
  await ap.getByRole('button', { name: 'Continue' }).click()
  await ap.getByLabel('Secret Key').fill(danaKey)
  await ap.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await ap.getByRole('button', { name: 'Sign in' }).click()
  await dana.locator('.account').click()

  // Deleting dana: the password and the username typed out.
  await ap.getByRole('button', { name: 'Delete account' }).click()
  const del = ap.locator('dialog[open]')
  await del.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await del.getByLabel('Type dana to confirm').fill('alice')
  await del.getByRole('button', { name: 'Delete account' }).click()
  await del.getByText('Type dana to confirm.').waitFor()
  await del.getByLabel('Type dana to confirm').fill('dana')
  await shot(ap, '14-delete')
  await del.getByRole('button', { name: 'Delete account' }).click()
  await ap.getByText('Deleted dana on').waitFor()
  check(!(await ap.getByRole('button', { name: /^dana on/ }).count()) && (await ap.locator('.row', { hasText: 'Visa' }).count()) === 0, 'a deleted account is gone, with its vault')

  // Locked: the password changed, and nothing with the Secret Key outlives it.
  await ap.getByRole('button', { name: /^alice on/ }).click()
  await ap.getByRole('button', { name: 'Show the code' }).click()
  await ap.getByLabel('Password for alice').fill(NEW_PASSWORD)
  await ap.getByRole('button', { name: 'Continue' }).click()
  await code.waitFor()
  await ap.getByRole('button', { name: 'Lock', exact: true }).click()
  await ap.getByRole('heading', { name: 'Unlock Plaintext' }).waitFor()
  check(!(await ap.locator('svg.qr').count()), 'locking takes the sign-in code away')
  if (CHROME) check((await liveElements(ap, secretKey)) === 0, 'nothing that showed the Secret Key outlives the lock, even detached')
  await ap.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await ap.getByRole('button', { name: 'Unlock' }).click()
  await ap.locator('.error:not(:empty)').waitFor()
  await ap.getByLabel('Password', { exact: true }).fill(NEW_PASSWORD)
  await ap.getByRole('button', { name: 'Unlock' }).click()
  await ap.locator('.row').first().waitFor()
  check(true, 'the new password unlocks, the old one doesn’t')

  // A change the server made but whose answer never came: another one waits, and the next unlock takes the new password.
  const LAST_PASSWORD = 'the very last horse battery staple'
  await ap.getByRole('button', { name: 'Settings' }).click()
  await ap.getByRole('button', { name: /^alice on/ }).click()
  await ap.route(`${server}/v1/account/password`, async (r) => (await r.fetch(), r.abort()))
  await ap.getByRole('button', { name: 'Change password' }).click()
  await cp.getByLabel('Current password').fill(NEW_PASSWORD)
  await cp.getByLabel('New password').fill(LAST_PASSWORD)
  await cp.getByRole('button', { name: 'Change password' }).click()
  await cp.getByText(/Couldn.t reach/).waitFor()
  await ap.unroute(`${server}/v1/account/password`)
  await cp.getByRole('button', { name: 'Change password' }).click()
  await cp.getByText('didn’t hear whether your last password change went through').waitFor()
  check(true, 'a change whose answer was lost isn’t tried again over it')
  await cp.getByRole('button', { name: 'Cancel' }).click()
  await ap.getByRole('button', { name: 'Lock', exact: true }).click()
  await ap.getByLabel('Password', { exact: true }).fill(NEW_PASSWORD)
  await ap.getByRole('button', { name: 'Unlock' }).click()
  await ap.getByText('You changed this account’s password in this browser').waitFor()
  await ap.getByLabel('Password', { exact: true }).fill(LAST_PASSWORD)
  await ap.getByRole('button', { name: 'Unlock' }).click()
  await ap.locator('.row').first().waitFor()
  check(true, 'after a lost answer, the new password unlocks and the old one says why not')

  // ---------- Agents and the audit log (UI.md "Agents") ----------
  // A vault alice can share (the web app makes none yet), with the CLI, then a sync to bring it here.
  asAlice(secretKey, LAST_PASSWORD, 'vault', 'create', 'Deploy')
  await ap.getByRole('button', { name: 'Lock', exact: true }).click()
  await ap.getByLabel('Password', { exact: true }).fill(LAST_PASSWORD)
  await ap.getByRole('button', { name: 'Unlock' }).click()
  await ap.locator('.row').first().waitFor()
  await ap.getByRole('button', { name: 'Agents', exact: true }).click()
  await ap.getByText('No agents yet.').waitFor()
  await ap.getByRole('button', { name: 'New agent' }).click()
  const na = ap.locator('dialog[open]')
  await na.getByLabel('Name').waitFor()
  // Shared is the one the 1PUX import made.
  const ticks = na.locator('.agent-vault > .check')
  check(JSON.stringify((await ticks.allTextContents()).sort()) === '["Deploy","Personal","Shared"]', 'New agent offers the vaults alice owns, never Account')
  check(await na.getByRole('button', { name: 'Create' }).isDisabled(), 'Create waits for a vault')
  await na.getByLabel('Name').fill('Deploy-Bot')
  await na.getByRole('checkbox', { name: 'Deploy', exact: true }).check()
  const deploy = na.locator('.agent-vault', { hasText: 'Deploy' })
  check((await deploy.getByLabel('Can see').inputValue()) === 'use' && (await deploy.getByLabel('Can change').inputValue()) === 'none', 'a ticked vault starts at use without seeing, no changes')
  check(!(await deploy.getByRole('checkbox', { name: 'Let it compare values' }).isVisible()), 'comparing values shows only with names only')
  await deploy.getByLabel('Can see').selectOption({ label: 'Names only' })
  await deploy.getByRole('checkbox', { name: 'Let it compare values' }).check()
  await deploy.getByLabel('Can see').selectOption({ label: 'Use without seeing' })
  await deploy.getByLabel('Can see').selectOption({ label: 'Names only' })
  check(!(await deploy.getByRole('checkbox', { name: 'Let it compare values' }).isChecked()), 'leaving names only turns comparing values off')
  await deploy.getByLabel('Can see').selectOption({ label: 'Use without seeing' })
  await deploy.getByLabel('Can change').selectOption({ label: 'Add new items' })
  check(await deploy.getByText('Never changes or deletes an item').isVisible(), 'each choice says what it means')
  await deploy.getByLabel('Only items tagged (optional)').fill('ci, deploy')
  await na.getByLabel('Access expires').selectOption({ label: 'In a week' })
  await shot(ap, '15-new-agent')
  await na.getByRole('button', { name: 'Create' }).click()
  const keyBox = na.locator('.agent-key')
  await keyBox.waitFor()
  const agentKey = (await keyBox.textContent()).trim()
  check(agentKey.startsWith('ptk_'), 'the new agent’s key shows')
  check((await na.locator('pre', { hasText: 'plaintext run' }).count()) === 1 && (await na.locator('pre', { hasText: '"mcpServers"' }).count()) === 1, 'with the plaintext run and MCP snippets')
  await shot(ap, '16-agent-key')
  await ap.keyboard.press('Escape')
  check(await keyBox.isVisible(), 'Escape doesn’t take the key away before Done')
  await na.getByRole('button', { name: 'Done' }).click()
  const bot = ap.locator('.agent-list li', { hasText: 'deploy-bot' })
  await bot.waitFor()
  check((await bot.getByText('Deploy · uses without seeing · adds items · tagged ci, deploy', { exact: true }).isVisible()) && (await bot.getByText('Not used yet').isVisible()), 'the list shows its vault, what it may do there, and that it hasn’t been used')
  // Its row opens its page (UI.md "Agents"): its access per vault, with expiry.
  await bot.locator('.nav').click()
  const pg = ap.locator('.agent-page')
  await pg.getByText('Uses without seeing · adds items · tagged ci, deploy · until').waitFor()
  check(await pg.getByText('Nothing yet. What it opens, uses and changes in your vaults shows here.').isVisible(), 'its page shows its access and that it did nothing yet')
  // Change what it may do there: names only, comparing values, its tags gone.
  await pg.getByRole('button', { name: 'Change: deploy-bot in Deploy' }).click()
  const ch = ap.locator('dialog[open]')
  check(await ch.getByRole('button', { name: 'Save' }).isDisabled(), 'Save waits for a change')
  await ch.getByLabel('Can see').selectOption({ label: 'Names only' })
  await ch.getByRole('checkbox', { name: 'Let it compare values' }).check()
  await ch.getByLabel('Only items tagged (optional)').fill('')
  await ch.getByRole('button', { name: 'Save' }).click()
  await pg.getByText('Names only · adds items · compares values · until').waitFor()
  check(true, 'changing an agent’s access shows on its page')
  // More vaults, then one taken away again.
  await pg.getByRole('button', { name: 'Give access to more vaults' }).click()
  const more = ap.locator('dialog[open]')
  check(JSON.stringify((await more.locator('.agent-vault > .check').allTextContents()).sort()) === '["Personal","Shared"]', 'more vaults offers only those it isn’t in')
  await more.getByRole('checkbox', { name: 'Shared', exact: true }).check()
  await more.locator('.agent-vault', { hasText: 'Shared' }).getByLabel('Can see').selectOption({ label: 'See' })
  await more.getByRole('button', { name: 'Give access' }).click()
  await pg.getByText('Sees contents · no changes').waitFor()
  await pg.getByRole('button', { name: 'Change: deploy-bot in Shared' }).click()
  await ap.locator('dialog[open]').getByRole('button', { name: 'Take Shared away' }).click()
  await pg.getByText('Sees contents · no changes').waitFor({ state: 'detached' })
  check(ap.dialogs.at(-1)?.startsWith('Take Shared away from deploy-bot?'), 'giving it more vaults and taking one away, after asking')
  // The agent reads the vault with its key (the CLI, as a script would): its last activity, and the vault's timeline.
  execFileSync(CLI, ['ls'], { env: cliEnv({ PLAINTEXT_SERVER: server, PLAINTEXT_AGENT_KEY: agentKey }), stdio: 'pipe', timeout: 60_000 })
  await ap.getByRole('button', { name: 'Settings', exact: true }).click()
  await ap.getByRole('button', { name: 'Open Agents' }).click()
  await bot.getByText(/^Last active/).waitFor()
  // Each name is isolated (FSI…PDI) in the line.
  await ap.locator('.timeline li', { hasText: /deploy-bot\u2069 opened the vault/ }).waitFor()
  check((await ap.locator('.timeline li', { hasText: /alice\u2069 changed who has access/ }).count()) > 0, 'its read shows as its last activity and on the vault’s timeline, with alice’s change')
  await shot(ap, '17-agents')
  // Its page lists what it did, by vault; Back goes to the list.
  await bot.locator('.nav').click()
  await pg.locator('.timeline li', { hasText: /deploy-bot\u2069 listed items/ }).waitFor()
  check(await pg.locator('.timeline li', { hasText: 'Deploy ·' }).first().isVisible(), 'its page lists what it did, and in which vault')
  await shot(ap, '17b-agent-page')
  await pg.getByRole('button', { name: 'Back' }).click()
  await bot.waitFor()
  await ap.emulateMedia({ colorScheme: 'dark' })
  await ap.setViewportSize({ width: 390, height: 844 })
  await ap.waitForTimeout(300)
  check(await ap.evaluate(() => document.documentElement.scrollWidth <= innerWidth), 'Agents fits a phone, with no sideways scrolling')
  await shot(ap, '18-phone-agents-dark')
  await ap.setViewportSize({ width: 1280, height: 820 })
  await ap.emulateMedia({ colorScheme: 'light' })
  // The off switch asks first, then the key stops working.
  await bot.getByRole('switch').click()
  await bot.getByText('· Off').waitFor()
  check(ap.dialogs.some((m) => m.startsWith('Turn off deploy-bot?')), 'turning an agent off asks first')
  let works = true
  try {
    execFileSync(CLI, ['ls'], { env: cliEnv({ PLAINTEXT_SERVER: server, PLAINTEXT_AGENT_KEY: agentKey }), stdio: 'pipe', timeout: 60_000 })
  } catch {
    works = false
  }
  check(!works && (await bot.getByRole('switch').isDisabled()), 'a turned-off agent’s key stops working, for good')
  // Removed: it leaves its vaults, after asking, and the list.
  await bot.locator('.nav').click()
  await pg.getByRole('button', { name: 'Remove agent' }).click()
  await ap.getByRole('button', { name: 'New agent' }).waitFor()
  check(ap.dialogs.at(-1)?.startsWith('Remove deploy-bot?\n\nIts key stops working everywhere, and Deploy gets a new key.') && !(await bot.count()), 'Remove agent asks first, and the agent leaves the list')
  // A key on screen goes when Plaintext locks: here another tab takes it over.
  await ap.getByRole('button', { name: 'New agent' }).click()
  await na.getByLabel('Name').fill('ci')
  await na.getByRole('checkbox', { name: 'Deploy', exact: true }).check()
  await na.locator('.agent-vault', { hasText: 'Deploy' }).getByLabel('Can see').selectOption({ label: 'Names only' })
  await na.getByRole('button', { name: 'Create' }).click()
  await keyBox.waitFor()
  check((await na.locator('pre', { hasText: '--strict-mcp-config' }).count()) === 1 && !(await na.locator('pre', { hasText: 'plaintext run' }).count()), 'an agent with names only everywhere gets the locked-down MCP command')
  const ciKey = (await keyBox.textContent()).trim()
  const tab = await newPage(acc)
  await tab.goto(`${elsewhere}/app/`)
  await tab.getByRole('button', { name: 'Use Plaintext here' }).click()
  await ap.getByRole('heading', { name: 'Plaintext is open in another tab' }).waitFor()
  check(!(await ap.locator('dialog').count()), 'locking takes a new agent’s key off the screen')
  if (CHROME) check((await liveElements(ap, ciKey)) === 0, 'nothing that showed an agent’s key outlives the lock, even detached')
  for (let i = errors.length - 1; i >= 0; i--) if (/net::ERR_FAILED|Failed to fetch|Load failed|access control|status of 401|CORS request did not succeed/i.test(errors[i])) errors.splice(i, 1)
  await acc.close()

  // ---------- Sharing, people and the Inbox (UI.md "Vaults and sharing", "Inbox") ----------
  // Alice (the admin, on a desktop in light mode) invites bob (a phone in dark mode); the main server needs invites.
  const sc = await browser.newContext({ viewport: { width: 1280, height: 820 }, colorScheme: 'light', ...(CHROME && { permissions: ['clipboard-read', 'clipboard-write'] }) })
  const al = await newPage(sc)
  await al.goto(APP)
  await al.getByRole('button', { name: 'Sign in' }).click()
  await al.getByRole('button', { name: 'Continue' }).click()
  await al.getByLabel('Secret Key').fill(secretKey)
  await al.getByLabel('Password', { exact: true }).fill(LAST_PASSWORD)
  await al.getByRole('button', { name: 'Sign in' }).click()
  await al.locator('.row').first().waitFor()
  const peopleOf = async (p) => {
    await p.locator('.side').getByRole('button', { name: 'People', exact: true }).click()
    await p.getByRole('heading', { name: 'People', exact: true }).waitFor()
  }
  /** Add people → With a link, `vaults` picked: gives the link. */
  const inviteLink = async (vaults = []) => {
    await al.getByRole('button', { name: 'Add people' }).click()
    const add = al.locator('dialog[open]')
    await add.getByText('With a link').click()
    for (const v of vaults) await add.getByLabel(`Access to ${v}`).selectOption('writer')
    if (vaults.length) await shot(al, '24-add-people')
    await add.getByRole('button', { name: 'Make an invite link' }).click()
    const link = (await add.locator('code.invite').textContent()).trim()
    check(link.startsWith('plaintext:invite:') && link.endsWith(`:${server}`) && (await add.locator('svg.qr').count()) === 1, 'an admin makes an invite, with its code')
    await al.keyboard.press('Escape')
    await al.keyboard.press('Escape')
    await al.waitForTimeout(300) // Chrome's second Escape closes it, and it opens again
    check(await add.locator('code.invite').isVisible(), 'only Done closes a link shown once')
    await add.getByRole('button', { name: 'Done' }).click()
    return link
  }
  await peopleOf(al)
  const invite = await inviteLink()
  const bc = await browser.newContext({ viewport: { width: 390, height: 844 }, colorScheme: 'dark', isMobile: CHROME, hasTouch: true })
  const bp = await newPage(bc)
  await bp.goto(APP)
  await bp.getByRole('button', { name: 'Create account' }).click()
  await bp.getByRole('button', { name: 'Continue' }).click()
  await bp.getByLabel('Username', { exact: true }).fill('bob')
  await bp.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await bp.getByLabel('Invite code').fill(invite)
  await bp.getByRole('button', { name: 'Create account' }).click()
  await bp.getByRole('heading', { name: 'Save your Emergency Kit' }).waitFor()
  await bp.evaluate(() => (window.print = () => {}))
  await bp.getByRole('button', { name: 'Print or save as PDF' }).click()
  await bp.getByRole('button', { name: 'I’ve saved it' }).click()
  await bp.locator('.row').first().waitFor()
  check(true, 'bob signs up with alice’s invite')
  /** Bob's side menu, shut on a phone. */
  const bside = async () => {
    if (!(await bp.locator('.shell.side-open').count())) await bp.getByRole('button', { name: 'Vaults', exact: true }).click()
    await bp.waitForTimeout(300)
  }
  const brelock = async () => {
    await bside()
    await bp.getByRole('button', { name: 'Lock', exact: true }).click()
    await bp.getByLabel('Password', { exact: true }).fill(PASSWORD)
    await bp.getByRole('button', { name: 'Unlock' }).click()
    await bp.locator('.row').first().waitFor()
  }
  // Bob's own code, as his Settings shows it, for alice to scan.
  await bside()
  await bp.getByRole('button', { name: 'Settings', exact: true }).click()
  await bp.getByRole('button', { name: /^bob on/ }).click()
  await bp.locator('.verify-code svg.qr').waitFor()
  await bp.waitForTimeout(400)
  await shot(bp, '19-phone-fingerprint-dark')
  await qrShot(bp.locator('.verify-code svg.qr'), `${shots}/bob-code.png`)
  await bp.keyboard.press('Escape')
  await bp.locator('.row').first().waitFor()

  // A new vault, shared with bob once he's verified by his scanned code. Made while a new item is being typed, it leaves that open.
  await al.locator('.side').getByRole('button', { name: 'All items' }).click()
  await al.getByRole('button', { name: 'New item', exact: true }).first().click()
  await al.locator('.detail').getByLabel('Title').fill('Half typed')
  await al.locator('.side').getByRole('button', { name: 'New vault' }).click()
  await al.locator('dialog[open]').getByLabel('Name').fill('Family')
  await al.locator('dialog[open]').getByRole('button', { name: 'Create' }).click()
  await al.locator('.side').getByRole('button', { name: /^Family/ }).waitFor()
  check((await al.locator('.detail').getByLabel('Title').inputValue()) === 'Half typed', 'a vault made beside an open editor keeps what’s typed there')
  await al.locator('.side').getByRole('button', { name: /^Family/ }).click() // and discards it, asked
  await al.locator('.vault-bar', { hasText: 'Family' }).waitFor()
  check(await al.locator('.vault-bar').getByText('Can manage · 1 member').isVisible(), 'a new vault is yours to manage, with just you in it')
  await al.locator('.vault-bar').getByRole('button', { name: 'Share' }).click()
  const share = al.locator('dialog[open]')
  await share.getByLabel('Username', { exact: true }).fill('nobody')
  await share.getByRole('button', { name: 'Find' }).click()
  await share.getByText('Nobody on').waitFor()
  check(!/false|null/.test(await share.locator('.found').textContent()), 'a name nobody has says so, and nothing stray')
  check(!(await share.getByRole('button', { name: 'Share', exact: true }).isVisible()), 'Share waits until someone is found')
  // Bob is offered by name, whatever part of it is typed.
  await share.getByLabel('Username', { exact: true }).fill('zz')
  check(!(await share.locator('.targets').isVisible()), 'a name that fits nobody offers nobody')
  await share.getByLabel('Username', { exact: true }).fill('bo')
  await share.locator('.target', { hasText: 'bob' }).click()
  await share.getByText('Not verified').waitFor()
  await shot(al, '20-share-vault')
  await share.getByRole('button', { name: 'Verify bob' }).click()
  const ver = al.locator('dialog[open]').last()
  await ver.locator('.fingerprint').nth(1).waitFor()
  check((await ver.locator('.fingerprint').count()) === 2 && (await ver.locator('svg.qr').count()) === 1, 'Verify shows both fingerprints and your code')
  await shot(al, '21-verify')
  await ver.getByRole('button', { name: 'Scan their code' }).click()
  await al.locator('dialog[open]').last().locator('input[type=file]').setInputFiles(`${shots}/bob-code.png`)
  await ver.getByText('bob is verified').waitFor()
  check(true, 'scanning bob’s code verifies him')
  await ver.getByRole('button', { name: 'Done' }).click()
  await share.locator('.found .verified').waitFor()
  await share.getByLabel('Access', { exact: true }).selectOption('writer')
  await share.getByRole('button', { name: 'Share', exact: true }).click()
  await al.getByText('bob can edit Family now').waitFor()
  await al.locator('.vault-bar').getByText('2 members').waitFor()
  check(true, 'the vault is shared with bob')
  // The same sheet lists him now, and changes his role where it stands.
  const mem = share
  const bobRow = mem.locator('.people li', { hasText: 'bob' })
  const bobRole = bobRow.getByLabel('Access for bob')
  await bobRow.waitFor()
  check((await bobRow.getByText('Verified').isVisible()) && (await bobRole.inputValue()) === 'writer', 'members show bob’s role and that he’s verified')
  check((await share.getByLabel('Username', { exact: true }).inputValue()) === '' && !(await share.locator('.target', { hasText: 'bob' }).count()), 'the field is ready for the next person, and bob isn’t offered again')
  await bobRole.selectOption('reader')
  await al.getByText('bob can view Family now').waitFor()
  await bobRole.selectOption('writer')
  await al.getByText('bob can edit Family now').waitFor()
  check((await bobRole.inputValue()) === 'writer', 'a role changes in place, both ways')
  check(await mem.getByRole('button', { name: 'Leave vault' }).isVisible(), 'with someone in it, the vault can be left, not deleted')
  await mem.getByRole('button', { name: 'Rename' }).click()
  await al.locator('dialog[open]').last().getByLabel('Name').fill('Family vault')
  await al.locator('dialog[open]').last().getByRole('button', { name: 'Save' }).click()
  await mem.getByRole('heading', { name: 'Family vault' }).waitFor()
  await shot(al, '22-members')
  await mem.getByRole('button', { name: 'Done' }).click()
  await al.getByRole('button', { name: /^Family vault/ }).waitFor()
  check(true, 'renaming shows in the sidebar')

  // An item in it, sent to bob's Inbox; a link to it for one view.
  await al.getByRole('button', { name: /New item/ }).first().click()
  await al.locator('form.editor').getByLabel('Title').fill('Garage')
  await al.locator('form.editor').getByLabel('Username', { exact: true }).fill('gate-keeper')
  await al.locator('form.editor').getByLabel('Password', { exact: true }).fill('open-sesame-4711')
  await al.locator('form.editor').getByLabel('Notes', { exact: true }).fill('# The gate\nUse **both** hands, _then_ the `4711#*` code.\n- up\n- [manual](https://evil.example/m)\n\nOld: a*b*c __x__\n<img src=x onerror=alert(1)> [x](javascript:alert(1)) ![i](https://evil.example/i.png)')
  await al.getByRole('button', { name: 'Save' }).click()
  await al.locator('.item h2', { hasText: 'Garage' }).waitFor()
  // The vault's bar and the header keep inside the list, 300px here, with room to read the name and type a search.
  const was = al.viewportSize()
  for (const width of [780, 1180]) {
    await al.setViewportSize({ width, height: 820 })
    const fit = await al.evaluate(() => {
      const box = (s) => document.querySelector(s).getBoundingClientRect()
      const buttons = [...document.querySelectorAll('.vault-bar button')].map((b) => b.getBoundingClientRect())
      return { n: buttons.length, inside: buttons.every((r) => r.left >= box('.vault-bar .title').right && r.right <= box('.pane').right), title: box('.vault-bar .title').width, search: box('.search input').width }
    })
    check(fit.n === 2 && fit.inside && fit.title > 100 && fit.search > 80, `at ${width}px, the vault’s bar and the search fit the list ${JSON.stringify(fit)}`)
  }
  await al.setViewportSize(was)
  // Notes: Markdown shows as such, and nothing else in them does anything (DESIGN "Notes").
  const notesOf = (p) =>
    p.locator('.notes').evaluate((n) => ({
      heading: n.querySelector('[role=heading]')?.textContent,
      styled: [...n.querySelectorAll('strong, em, code')].map((e) => `${e.localName} ${e.textContent}`).join(', '),
      items: [...n.querySelectorAll('[role=listitem]')].map((e) => e.textContent),
      links: [...n.querySelectorAll('a')].map((a) => `${a.textContent}>${a.href}`),
      last: n.lastChild.textContent,
      others: [...n.querySelectorAll('*')].filter((e) => !['P', 'DIV', 'SPAN', 'STRONG', 'EM', 'CODE', 'A'].includes(e.tagName)).length,
    }))
  const notesShown = {
    heading: 'The gate',
    styled: 'strong both, em then, code 4711#*',
    items: ['• up', '• manual (https://evil.example/m)'],
    links: ['manual>https://evil.example/m', 'https://evil.example/m>https://evil.example/m', 'https://evil.example/i.png>https://evil.example/i.png'],
    last: 'Old: a*b*c __x__\n<img src=x onerror=alert(1)> [x](javascript:alert(1)) ![i](https://evil.example/i.png)',
    others: 0,
  }
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b) || (console.log(JSON.stringify(a)), false)
  check(same(await notesOf(al), notesShown), 'notes show their Markdown, links their address, and HTML stays text')
  await shot(al, '22b-notes')
  await al.locator('.item-actions').getByRole('button', { name: 'Share' }).click()
  const si = al.locator('dialog[open]')
  await si.getByRole('textbox', { name: 'Username' }).fill('bob')
  await si.getByRole('button', { name: 'Find' }).click()
  await si.locator('.found .verified').waitFor()
  await si.getByRole('button', { name: 'Send', exact: true }).click()
  await al.getByText('Sent to bob').waitFor()
  await al.locator('.item-actions').getByRole('button', { name: 'Share' }).click()
  await si.getByText('Create a link').click()
  await si.getByText('Only one view').click()
  await si.getByRole('button', { name: 'Create link' }).click()
  const linkUrl = await si.getByLabel('Link', { exact: true }).inputValue()
  check(linkUrl.startsWith(`https://getplaintext.org/s/#${server}/`), 'a link names the server and carries its key after the #')
  await shot(al, '23-share-link')
  await si.getByRole('button', { name: 'Done' }).click()
  // Opened on the share-link page (docs/s, as GitHub Pages serves it): a tap shows the item, and only once.
  // Chrome asks before a page it counts as public (the framer below, fulfilled by the test) loads a loopback frame.
  const vctx = await browser.newContext({ viewport: { width: 390, height: 844 }, colorScheme: 'dark', ...(CHROME && { permissions: ['local-network-access'] }) })
  const viewer = await newPage(vctx)
  await viewer.goto(linkUrl.replace('https://getplaintext.org', pages))
  await viewer.getByRole('button', { name: 'Show the item' }).click()
  await viewer.getByText('Garage').waitFor()
  check(!(await viewer.evaluate(() => location.hash)), 'a link opens on the share-link page after a tap, and its key leaves the address bar')
  check(same(await notesOf(viewer), notesShown), 'and the share-link page shows them the same way')
  await shot(viewer, '23b-share-link-opened-dark')
  const again = await newPage(vctx)
  await again.goto(linkUrl.replace('https://getplaintext.org', pages))
  await again.getByRole('button', { name: 'Show the item' }).click()
  await again.getByText('This link has expired or was already used').waitFor()
  check(true, 'a one-view link opens once')
  // A link shows only the fields left ticked.
  await al.locator('.item-actions').getByRole('button', { name: 'Share' }).click()
  await si.getByText('Create a link').click()
  await si.getByRole('checkbox', { name: 'Username' }).uncheck()
  await shot(al, '23c-share-link-fields')
  await si.getByRole('button', { name: 'Create link' }).click()
  const partUrl = await si.getByLabel('Link', { exact: true }).inputValue()
  await si.getByRole('button', { name: 'Done' }).click()
  const part = await newPage(vctx)
  await part.goto(partUrl.replace('https://getplaintext.org', pages))
  await part.getByRole('button', { name: 'Show the item' }).click()
  await part.getByText('Garage').waitFor()
  check((await part.getByText('Password', { exact: true }).count()) && !(await part.getByText('Username', { exact: true }).count()), 'a link leaves out the fields unticked')
  await shot(part, '23d-share-link-fields-opened')
  // A Wi-Fi item's code: drawn on a press, hidden on another; none for a network a code can't hold.
  await al.getByRole('button', { name: /New item/ }).first().click()
  const wf = al.locator('form.editor')
  await wf.locator('select').first().selectOption('wifi')
  await wf.getByLabel('Title').fill('Guest network')
  await wf.getByRole('textbox', { name: 'Network name', exact: true }).fill('Café; "5G"')
  await wf.getByLabel('Wireless password', { exact: true }).fill('p;a:s,s\\"w')
  await wf.getByRole('textbox', { name: 'Security', exact: true }).fill('WPA2')
  await al.getByRole('button', { name: 'Save' }).click()
  await al.locator('.item h2', { hasText: 'Guest network' }).waitFor()
  check(!(await al.getByRole('img', { name: 'Wi-Fi QR code' }).count()), 'a Wi-Fi item keeps its code hidden')
  await al.getByRole('button', { name: 'Show QR code' }).click()
  check(await al.getByRole('img', { name: 'Wi-Fi QR code' }).isVisible(), 'Show QR code draws it')
  await shot(al, '23e-wifi-code')
  await al.getByRole('button', { name: 'Hide QR code' }).click()
  check(!(await al.getByRole('img', { name: 'Wi-Fi QR code' }).count()), 'and Hide QR code takes it away')
  // SSH keys: generated (Ed25519 by the core, RSA by the browser), imported with a passphrase from a file, and saved as one.
  {
    const ssh = (...args) => execFileSync('ssh-keygen', args, { encoding: 'utf8' })
    const keyFile = join(cliHome, 'id_web'), saved = join(cliHome, 'saved')
    const editor = al.locator('form.editor')
    const box = (label) => editor.getByRole('textbox', { name: label, exact: true })
    /** The public key and fingerprint in the editor are what ssh-keygen works out from the private key beside them. */
    const agrees = async (what) => {
      writeFileSync(saved, await box('Private key').inputValue(), { mode: 0o600 })
      const [mine, print] = [await box('Public key').inputValue(), await box('Fingerprint').inputValue()]
      const theirs = ssh('-y', '-f', saved).trim().split(' ').slice(0, 2).join(' ')
      check(mine.split(' ').slice(0, 2).join(' ') === theirs && ssh('-l', '-f', saved).split(' ')[1] === print, what)
    }
    await al.getByRole('button', { name: /New item/ }).first().click()
    await editor.locator('select').first().selectOption('ssh_key')
    await editor.getByLabel('Title').fill('Deploy key')
    await editor.getByRole('button', { name: 'Generate key' }).click()
    await al.waitForFunction(() => document.querySelector('form.editor textarea.mono')?.value.includes('OPENSSH'))
    await agrees('Generate key fills an Ed25519 key, its public key and fingerprint')
    await editor.getByLabel('Type of key').selectOption('3072')
    const before = await box('Private key').inputValue()
    await editor.getByRole('button', { name: 'Generate key' }).press('Enter')
    await al.waitForFunction((was) => ![was, ''].includes(document.querySelector('form.editor textarea.mono')?.value), before, { timeout: 60_000 })
    check((await box('Public key').inputValue()).startsWith('ssh-rsa '), 'and an RSA one')
    check(await editor.getByRole('button', { name: 'Generate key' }).evaluate((e) => e === document.activeElement), 'and leaves the focus on its button')
    await agrees('ssh-keygen reads it too')
    // A key typed while one is being made stays.
    await al.evaluate(() => {
      const make = crypto.subtle.generateKey.bind(crypto.subtle)
      window.made = new Promise((done) => (crypto.subtle.generateKey = async (...a) => { const k = await make(...a); setTimeout(done, 500); return k }))
    })
    await editor.getByLabel('Type of key').selectOption('3072')
    await editor.getByRole('button', { name: 'Generate key' }).click()
    await box('Private key').fill('mine')
    check(await al.getByRole('button', { name: 'Save', exact: true }).isDisabled(), 'Save waits for a key being made')
    await al.evaluate(() => window.made)
    check(await box('Private key').evaluate((e) => e === document.activeElement), 'and whoever was typing stays in that field')
    check((await box('Private key').inputValue()) === 'mine', 'a key that comes late doesn’t replace what was typed meanwhile')
    // Nor does one that comes after its button was drawn anew, a field having gone meanwhile, get lost.
    await box('Private key').fill('')
    await editor.getByLabel('Type of key').selectOption('3072')
    await al.evaluate(() => (window.first = document.querySelector('form.editor .ssh-tools')))
    await editor.getByRole('button', { name: 'Generate key' }).press('Enter')
    await editor.getByRole('button', { name: 'Remove Fingerprint' }).press('Enter')
    check(await al.evaluate(() => !window.first.isConnected), 'removing a field draws the sections anew')
    await al.waitForFunction(() => document.querySelector('form.editor textarea.mono')?.value.includes('OPENSSH'), null, { timeout: 60_000 })
    await agrees('and a key made meanwhile still lands')
    ssh('-q', '-t', 'ed25519', '-N', 'open sesame', '-C', 'laptop', '-f', keyFile)
    await editor.getByRole('button', { name: 'Import key' }).press('Enter') // WebKit's buttons take no focus from a click
    const im = al.locator('dialog[open]').last()
    await im.getByLabel('Private key').fill(readFileSync(`${keyFile}.pub`, 'utf8'))
    await im.getByRole('button', { name: 'Import', exact: true }).click()
    await im.getByText('This is a public key.').waitFor()
    await im.locator('input[type=file]').setInputFiles(keyFile)
    await im.getByLabel('Passphrase').fill('sesame')
    await im.getByRole('button', { name: 'Import', exact: true }).click()
    await im.getByText("That isn't this key's passphrase.").waitFor()
    await shot(al, '23f-ssh-import')
    await im.getByLabel('Passphrase').fill('open sesame')
    await im.getByLabel('Passphrase').press('Enter')
    await im.waitFor({ state: 'detached' })
    check((await box('Public key').inputValue()) === readFileSync(`${keyFile}.pub`, 'utf8').trim(), 'Import key says why it can’t, asks for the passphrase and takes the right one')
    check(await editor.getByRole('button', { name: 'Import key' }).evaluate((e) => e === document.activeElement), 'and leaves the focus on Import key')
    // A key saved behind its passphrase: Import key opens that one.
    await box('Private key').fill(readFileSync(keyFile, 'utf8'))
    await editor.getByRole('button', { name: 'Import key' }).click()
    await im.getByLabel('Passphrase').fill('open sesame')
    await im.getByLabel('Passphrase').press('Enter')
    await im.waitFor({ state: 'detached' })
    check((await box('Fingerprint').inputValue()) === ssh('-l', '-f', `${keyFile}.pub`).split(' ')[1], 'and opens a key that was saved with one')
    await agrees('without it from then on')
    // An item with only its private key shows the rest, and saves it as a file.
    await box('Public key').fill('')
    await box('Fingerprint').fill('')
    await shot(al, '23g-ssh-editor')
    await al.getByRole('button', { name: 'Save', exact: true }).click()
    await al.locator('.item h2', { hasText: 'Deploy key' }).waitFor()
    check(await al.locator('.item').getByText(readFileSync(`${keyFile}.pub`, 'utf8').split(' ')[1]).isVisible(), 'an item with only a private key shows its public key')
    await shot(al, '23h-ssh-item')
    await al.getByRole('button', { name: 'Save private key…' }).click()
    const [out] = await Promise.all([al.waitForEvent('download'), al.locator('dialog[open]').getByRole('button', { name: 'Save file' }).click()])
    rmSync(saved)
    await out.saveAs(saved)
    chmodSync(saved, 0o600)
    check(out.suggestedFilename() === 'id_ed25519' && ssh('-y', '-f', saved).split(' ')[1] === readFileSync(`${keyFile}.pub`, 'utf8').split(' ')[1], 'Save private key… gives a file ssh-keygen reads')
  }
  // Neither page runs inside another one (GitHub Pages sends no frame-ancestors): a page elsewhere framing them gets nothing.
  // From a secure page (another local origin), as an attacker's https:// page would be.
  const framer = await newPage(vctx)
  await framer.route(`${elsewhere}/framer`, (r) => r.fulfill({ contentType: 'text/html', body: `<iframe src="${pages}/s/#${linkUrl.split('#')[1]}"></iframe><iframe src="${pages}/app/"></iframe>` }))
  await framer.goto(`${elsewhere}/framer`, { waitUntil: 'commit' })
  const [sf, af] = [framer.frameLocator('iframe').first(), framer.frameLocator('iframe').last()]
  await sf.getByText('Open this link on its own').waitFor()
  await af.getByText('Plaintext doesn’t open inside another page.').waitFor()
  check(true, 'the share-link page and the app refuse to run inside another page')
  await vctx.close()

  // Bob: the shared vault after a sync, and the item in his Inbox, with its badge.
  await brelock()
  await bside()
  await bp.getByRole('button', { name: /^Family vault/ }).waitFor()
  check(true, 'bob sees the shared vault')
  await bp.locator('.nav .badge', { hasText: '1' }).waitFor()
  check(true, 'the Inbox shows a count')
  await bp.getByRole('button', { name: /^Inbox/ }).click()
  await bp.locator('.messages li', { hasText: 'Garage' }).waitFor()
  check(await bp.locator('.messages li').getByText('Verified').isVisible(), 'the Inbox says the sender is verified')
  await bp.waitForTimeout(400) // the side menu slides shut
  await shot(bp, '24-phone-inbox-dark')
  await bp.getByRole('button', { name: 'Save to vault' }).click()
  await bp.getByText('Saved to').waitFor()
  await bp.getByText('Items people send you').waitFor()
  await bp.locator('.nav .badge').waitFor({ state: 'detached' })
  check(true, 'saving empties the Inbox, and its count goes')
  await bp.getByRole('button', { name: 'Back', exact: true }).click()
  await bp.locator('.row', { hasText: 'Garage' }).first().waitFor()
  check(true, 'the saved item is in bob’s list')

  // A change bob makes in the shared vault that doesn't reach the server (its push refused here) stays on his phone.
  await bside()
  await bp.getByRole('button', { name: /^Family vault/ }).click()
  await bp.locator('.row', { hasText: 'Garage' }).first().click()
  await bp.getByRole('button', { name: 'Edit' }).click()
  await bp.locator('form.editor').getByLabel('Notes', { exact: true }).fill('Changed on the phone')
  await bp.route(`${server}/v1/vaults/**`, (r) => (r.request().method() === 'GET' ? r.continue() : r.abort()))
  await bp.getByRole('button', { name: 'Save' }).click()
  await bp.getByText('Changed on the phone').waitFor()
  await bp.getByRole('button', { name: 'Back to the list' }).click()

  // Removing bob replaces the key: his next sync drops the vault.
  await al.getByRole('button', { name: /^Family vault/ }).click()
  await al.locator('.vault-bar').getByRole('button', { name: 'Share' }).click()
  await mem.getByRole('button', { name: 'Remove bob' }).click()
  await al.getByText('Removed bob').waitFor()
  await mem.locator('.people li', { hasText: 'bob' }).waitFor({ state: 'detached' })
  check(al.dialogs.some((m) => m.includes('gets a new key')), 'removing someone says the key is replaced, and does it')
  await mem.getByRole('button', { name: 'Done' }).click()
  await bp.unroute(`${server}/v1/vaults/**`)
  await brelock()
  // His change to it can't be sent now: the banner offers to review it and drop it.
  await bp.locator('.banner').getByRole('button', { name: 'Review…' }).click()
  const unsent = bp.locator('dialog[open]')
  await unsent.getByRole('heading', { name: 'Unsent changes to Family vault' }).waitFor()
  check(await unsent.getByText('Added or edited: Garage').isVisible() && (await unsent.getByText('can’t be recovered once dropped').count()) + (await unsent.getByText("can't be recovered once dropped").count()) > 0, 'the review says what would be lost, and that it can’t come back')
  check(await bp.evaluate(() => document.activeElement?.textContent) === 'Keep', 'the review starts on Keep, so Enter drops nothing')
  await shot(bp, '25-phone-unsent-dark')
  await unsent.getByRole('button', { name: 'Drop changes' }).click()
  await bp.getByText('Dropped 1 unsent change to Family vault.').waitFor()
  check(!(await bp.locator('.banner').getByRole('button', { name: 'Review…' }).count()), 'dropping them clears the warning')
  await bside()
  await bp.getByRole('button', { name: /^Personal/ }).waitFor()
  check(!(await bp.getByRole('button', { name: /^Family vault/ }).count()), 'a removed member loses the vault')

  // Account (the account's own login): Members, no Share, and nothing stray (a false the DOM would write out).
  await al.getByRole('button', { name: /^Account/ }).click()
  await al.locator('.vault-bar', { hasText: 'Account' }).waitFor()
  check(!(await al.locator('.vault-bar').getByRole('button', { name: 'Share' }).count()) && !/false|null/.test(await al.locator('.vault-bar').textContent()), 'Account can’t be shared, and says nothing stray')
  // Leaving a vault of your own deletes it when nobody else is in it.
  await al.getByRole('button', { name: 'Vaults and sharing' }).click()
  await al.locator('.sharing').getByRole('button', { name: 'New vault' }).click()
  await al.locator('dialog[open]').getByLabel('Name').fill('Scratch')
  await al.locator('dialog[open]').getByRole('button', { name: 'Create' }).click()
  await al.locator('.vault-bar', { hasText: 'Scratch' }).waitFor()
  await al.locator('.vault-bar').getByRole('button', { name: 'Share' }).click()
  await al.locator('dialog[open]').getByRole('button', { name: 'Delete vault' }).click()
  await al.getByText('Deleted Scratch').waitFor()
  await al.getByRole('button', { name: /^Scratch/ }).waitFor({ state: 'detached' })
  check(al.dialogs.some((m) => m.startsWith('Delete Scratch?') && m.includes('Nobody else can use this vault now')), 'it says the vault will be deleted, then the vault is gone')
  // The Account vault too, after saying what's in it.
  await al.getByRole('button', { name: /^Account/ }).click()
  await al.locator('.vault-bar', { hasText: 'Account' }).getByRole('button', { name: 'Members' }).click()
  await al.locator('dialog[open]').getByRole('button', { name: 'Delete vault' }).click()
  await al.getByText('Deleted Account').waitFor()
  await al.getByRole('button', { name: /^Account/ }).waitFor({ state: 'detached' })
  check(al.dialogs.some((m) => m.startsWith('Delete Account?') && m.includes('save your Emergency Kit')), 'the Account vault can be deleted, after saying it holds the account’s login')

  // ---------- People and a team (UI.md "People") ----------
  // Alice makes one; once it's paid for (behind the server's back, as Stripe's webhook would) she invites bob, who joins.
  await al.locator('.side').getByRole('button', { name: 'New vault' }).click()
  await al.locator('dialog[open]').getByLabel('Name').fill('Fam vault')
  await al.locator('dialog[open]').getByRole('button', { name: 'Create' }).click()
  await al.getByText('Made Fam vault.').waitFor()
  await peopleOf(al)
  const team = al.locator('.team-box')
  await team.getByRole('button', { name: 'Make a team' }).click()
  await al.locator('dialog').getByLabel('Name').fill('Fam')
  await al.locator('dialog').getByLabel('People').fill('2')
  await al.getByRole('button', { name: 'Make team' }).click()
  await team.getByText('not paid for yet').waitFor()
  check(await team.getByText('Once it’s paid for, invite').isVisible(), 'a new team says to pay for it before inviting')
  sql(`UPDATE teams SET until = CAST(strftime('%s', 'now') AS INTEGER) + 30 * 86400, seats = 2`)
  sql(`UPDATE team_members SET covered_since = CAST(strftime('%s', 'now') AS INTEGER)`)
  await peopleOf(al)
  await team.getByText('2 seats paid for, paid until').waitFor()
  // Bob, by username, with a vault at once.
  await al.getByRole('button', { name: 'Add people' }).click()
  const add = al.locator('dialog[open]')
  const go = add.locator('.actions .primary')
  check((await go.textContent()) === 'Invite' && (await go.isDisabled()), 'nobody is invited before they’re found')
  await add.getByLabel('Username', { exact: true }).fill('Bob')
  await add.getByRole('button', { name: 'Find' }).click()
  await add.locator('.found .verified').waitFor()
  await add.getByLabel('Access to Fam vault').selectOption('writer')
  await shot(al, '25-add-people')
  await go.click()
  await al.getByText('Invited bob.').waitFor()
  const brow = al.locator('.people-box li', { hasText: 'bob' })
  // Both at once: the page redraws more than once after the toast.
  const invited = al.waitForFunction(() => [...document.querySelectorAll('h2, h3')].some((h) => h.textContent.startsWith('Invited') && h.checkVisibility()) && [...document.querySelectorAll('.people-box li')].some((l) => l.textContent.includes('bob') && l.checkVisibility()))
  check(await invited.then(() => true, () => false), 'the owner invites bob by username')
  // The team is full now: another seat is only for sale to whoever's card pays for it.
  await al.getByRole('button', { name: 'Add people' }).click()
  check((await add.getByLabel('Give them a seat in Fam').isDisabled()) && (await add.getByText('No seat is free in Fam').isVisible()), 'a full team says so')
  await add.getByRole('button', { name: 'Cancel' }).click()
  sql(`UPDATE teams SET subscription = 'sub_test', buyer = owner`)
  await peopleOf(al)
  await al.getByRole('button', { name: 'Add people' }).click()
  await go.getByText('Add a seat and invite').waitFor()
  check(await add.getByText('One more seat costs $0.99 a month').isVisible(), 'with none free, the button buys a seat and says the price')
  await shot(al, '25-add-a-seat')
  // Enter in a field submits a form: here only the button may, since it charges the card.
  await add.getByText('With a link', { exact: true }).click()
  await add.getByLabel('Give them a seat in Fam').press('Enter')
  await al.waitForTimeout(300)
  check((await go.isEnabled()) && (await add.locator('.error').textContent()) === '' && !(await add.locator('.invite').count()), 'Enter in a field doesn’t buy a seat')
  await add.getByRole('button', { name: 'Cancel' }).click()
  sql(`UPDATE teams SET subscription = NULL, buyer = NULL`)
  // It waits in bob's Inbox, on its badge and in the tab's title too. He declines; asked again, he joins from People.
  const bmsg = bp.locator('.inbox .messages li')
  const inboxOf = async () => {
    await brelock()
    await bside()
    await bp.getByRole('button', { name: 'Inbox, 1 new' }).click()
    await bmsg.getByText('alice’s team Fam invites you.').waitFor()
  }
  await inboxOf()
  check((await bp.title()).startsWith('(1) ') && (await bmsg.getByRole('button', { name: 'Join', exact: true }).isVisible()), 'a team’s invite is in bob’s Inbox and counted')
  await bp.waitForTimeout(400) // the menu slides away
  await shot(bp, '25-phone-team-invite-dark')
  await bmsg.getByRole('button', { name: 'Decline' }).click()
  await bp.getByText('Declined alice’s team Fam.').waitFor()
  check(!(await bmsg.count()) && !(await bp.title()).startsWith('('), 'declined, it’s off the Inbox and its count')
  await peopleOf(al)
  await al.getByRole('button', { name: 'Add people' }).click()
  await add.getByLabel('Username', { exact: true }).fill('bob')
  await add.getByRole('button', { name: 'Find' }).click()
  await add.locator('.found .verified').waitFor()
  await go.click()
  await al.getByText('Invited bob.').last().waitFor()
  await bp.getByRole('button', { name: 'Back', exact: true }).click()
  await inboxOf()
  check(true, 'the same team can invite him again')
  await bp.getByRole('button', { name: 'Back', exact: true }).click()
  await bside()
  await peopleOf(bp)
  const bteam = bp.locator('.team-box')
  await bteam.getByText('alice’s team').waitFor()
  // Taken back while he looks at it: Join is refused, and it leaves the Inbox's count as well as People.
  sql('CREATE TABLE kept AS SELECT * FROM team_invites; DELETE FROM team_invites')
  await bteam.getByRole('button', { name: 'Join' }).click()
  await bteam.getByText('alice’s team').waitFor({ state: 'detached' })
  await bp.waitForFunction(() => !document.title.startsWith('('))
  check(true, 'a team invite taken back meanwhile leaves the Inbox’s count when Join is refused')
  sql('INSERT INTO team_invites SELECT * FROM kept; DROP TABLE kept')
  await bp.getByRole('button', { name: 'Back', exact: true }).click()
  await inboxOf() // counted again
  await bp.getByRole('button', { name: 'Back', exact: true }).click()
  await bside()
  await peopleOf(bp)
  await bteam.getByText('alice’s team').waitFor()
  await bteam.getByRole('button', { name: 'Join' }).click()
  await bteam.getByText('You’re in alice’s team').waitFor()
  check(bp.dialogs.some((m) => m.startsWith('Join alice’s team Fam?')), 'bob joins')
  check(!(await bp.title()).startsWith('('), 'joined from People, the invite is off the Inbox’s count too')
  await shot(bp, '25-phone-team-member-dark')
  // The owner sees him joined and verified (they verified each other above); his page has his vaults, and removes him.
  await peopleOf(al)
  await al.getByRole('heading', { name: 'In your team' }).waitFor()
  check((await brow.getByText('Verified').isVisible()) && (await brow.textContent()).includes('Last signed in'), 'the owner sees bob joined, verified')
  await shot(al, '25-team-owner')
  await brow.getByRole('button').click()
  await al.getByRole('heading', { name: 'bob', exact: true }).waitFor()
  const role = al.getByLabel('Access to Fam vault')
  check((await role.inputValue()) === 'writer', 'his page shows the vault he got with the invite')
  await role.selectOption('reader')
  await al.getByText('bob can view Fam vault now.').waitFor()
  await shot(al, '25-person')
  // Handed over and back: bob's own page has the owner's actions then.
  await al.getByRole('button', { name: 'Hand over the team' }).click()
  await al.locator('dialog[open]').getByRole('button', { name: 'Hand over', exact: true }).click()
  await al.getByText('bob owns the team now.').waitFor()
  await al.getByRole('button', { name: 'Hand over the team' }).waitFor({ state: 'detached' })
  await bp.getByRole('button', { name: 'Back', exact: true }).click()
  await bside()
  await peopleOf(bp)
  await bp.locator('.people-box li', { hasText: 'alice' }).getByRole('button').first().click()
  await bp.getByRole('button', { name: 'Hand over the team' }).click()
  await bp.locator('dialog[open]').getByRole('button', { name: 'Hand over', exact: true }).click()
  await bp.getByText('alice owns the team now.').waitFor()
  await peopleOf(al)
  await brow.getByRole('button').first().click()
  check(true, 'the team is handed over and back')
  await al.getByRole('button', { name: 'Remove from team' }).click()
  const rm = al.locator('dialog[open]')
  await rm.getByText('They keep the team’s cover').waitFor()
  check(await rm.getByLabel(/Also remove them from .*Fam vault/).isChecked(), 'removing offers the vaults too, ticked')
  await rm.getByRole('button', { name: 'Remove', exact: true }).click()
  await al.getByText('bob is out of your team and its vaults').waitFor()
  await al.getByRole('button', { name: 'Remove from team' }).waitFor({ state: 'detached' })
  await role.waitFor({ state: 'detached' })
  check(true, 'the owner removes bob, from the team and its vault')
  // A vault for him from his own page, then taken back there.
  await al.getByRole('button', { name: 'Share a vault' }).click()
  await add.getByLabel('Access to Fam vault').selectOption('reader')
  await go.click()
  await al.getByText('Shared with bob.').waitFor()
  await al.getByRole('button', { name: 'Remove from Fam vault' }).click()
  await al.getByText('Removed bob. The vault has a new key.').waitFor()
  await al.getByRole('button', { name: 'Back to People' }).click()
  await al.getByRole('button', { name: 'Delete team' }).click()
  await team.getByRole('button', { name: 'Make a team' }).waitFor()
  check(al.dialogs.some((m) => m.startsWith('Delete Fam?')), 'the owner deletes the team, asked first')
  // A link nobody has used yet is listed with what it gives, to copy again or take back.
  const spare = await inviteLink(['Fam vault'])
  const linkRow = al.locator('.people-box li', { hasText: 'Invite link' })
  await linkRow.waitFor()
  check((await linkRow.textContent()).includes('Fam vault') && /Until .*\d{4}/.test(await linkRow.textContent()), 'an unused link shows until when it works and its vaults')
  await linkRow.getByRole('button', { name: 'Copy link' }).click()
  if (CHROME) check((await al.evaluate(() => navigator.clipboard.readText())) === spare, 'the same link is copied again')
  await shot(al, '25-unused-link')
  await linkRow.getByRole('button', { name: 'Take back' }).click()
  await al.getByText('Took the invite link back.').waitFor()
  await linkRow.waitFor({ state: 'detached' })
  check(al.dialogs.at(-1).startsWith('Take this invite link back?') && sql('SELECT count(*) FROM invites WHERE used = 0').toString().trim() === '0', 'taken back, asked first, nobody can use it')
  // Someone new signs up with a link that has a vault picked: alice's next sync gives it to them.
  const zoes = await inviteLink(['Fam vault'])
  const zc = await browser.newContext({ viewport: { width: 1280, height: 820 } })
  const zp = await newPage(zc)
  await zp.goto(APP)
  await zp.getByRole('button', { name: 'Create account' }).click()
  await zp.getByRole('button', { name: 'Continue' }).click()
  await zp.getByLabel('Username', { exact: true }).fill('zoe')
  await zp.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await zp.getByLabel('Invite code').fill(zoes)
  await zp.getByRole('button', { name: 'Create account' }).click()
  await zp.getByRole('heading', { name: 'Save your Emergency Kit' }).waitFor()
  await zc.close()
  await al.getByRole('button', { name: 'All items', exact: true }).click()
  await al.getByRole('button', { name: 'Main menu' }).click()
  await al.getByRole('menuitem', { name: 'Sync now' }).click()
  await al.locator('.sync-line:empty').waitFor({ state: 'attached' })
  await peopleOf(al)
  await al.locator('.people-box li', { hasText: 'zoe' }).getByRole('button').click()
  await role.waitFor()
  check((await role.inputValue()) === 'writer', 'a link’s vault is shared at the next sync after they sign up')

  // The admin sees bob, verified, and can disable him.
  await al.getByRole('button', { name: 'Back to People' }).click()
  await brow.waitFor()
  check(await brow.getByText('Verified').isVisible(), 'People lists bob, verified')
  await shot(al, '25-people')
  await brow.getByRole('button').click()
  await al.getByRole('button', { name: 'Disable bob' }).click()
  await al.getByRole('button', { name: 'Enable bob' }).waitFor()
  check(al.dialogs.at(-1).startsWith('Disable bob?') && al.dialogs.at(-1).includes('You can enable them again here'), 'an admin disables someone, asked first')
  await shot(al, '25-people-disabled')
  // A mistake is undone, or deleted for good with the admin's own password.
  await al.getByRole('button', { name: 'Enable bob' }).click()
  await al.getByRole('button', { name: 'Disable bob' }).waitFor()
  check(sql("SELECT disabled FROM accounts WHERE username = 'bob'").toString().trim() === '0', 'the admin enables him again')
  await al.getByRole('button', { name: 'Disable bob' }).click()
  await al.getByRole('button', { name: 'Delete bob' }).click()
  const gone = al.locator('dialog[open]')
  await gone.getByText('This deletes bob’s account for good').waitFor()
  await gone.getByLabel('Password for alice', { exact: true }).fill('not her password')
  await gone.getByRole('button', { name: 'Delete', exact: true }).click()
  await gone.getByText('That’s not this account’s password').or(gone.getByText("That's not this account's password")).waitFor()
  await shot(al, '25-people-delete')
  await al.emulateMedia({ colorScheme: 'dark' })
  await al.setViewportSize({ width: 390, height: 844 })
  await al.waitForTimeout(400)
  await shot(al, '26-phone-people-dark')
  await gone.getByLabel('Password for alice', { exact: true }).fill(LAST_PASSWORD)
  await gone.getByRole('button', { name: 'Delete', exact: true }).click()
  await al.getByRole('heading', { name: 'People', exact: true }).waitFor()
  await brow.waitFor({ state: 'detached' })
  check(sql("SELECT count(*) FROM accounts WHERE username = 'bob'").toString().trim() === '0', 'the admin deletes his account for good')
  // Looking up nobody is the server's 404, and disabled bob's next request its 401.
  for (let i = errors.length - 1; i >= 0; i--) if (/status of (401|404)/i.test(errors[i])) errors.splice(i, 1)
  await bc.close()
  await sc.close()

  // ---------- Passkeys and security keys (last: alice keeps sign-in keys after it) ----------
  // On localhost, the server's own address: WebAuthn takes no IP address as an RP ID, and a copy on the
  // server's own host may ask its sign-in keys itself.
  const LOCAL = `http://localhost:${new URL(server).port}`
  const signInHere = async (p) => {
    await p.goto(`${LOCAL}/app/`)
    await p.getByRole('button', { name: 'Sign in' }).click()
    await p.getByRole('button', { name: 'Continue' }).click()
    await p.getByLabel('Secret Key').fill(secretKey)
    await p.getByLabel('Password', { exact: true }).fill(LAST_PASSWORD)
    await p.getByRole('button', { name: 'Sign in' }).click()
  }
  const kc = await browser.newContext({ viewport: { width: 1280, height: 820 }, ...(CHROME && { permissions: ['clipboard-read', 'clipboard-write'] }) })
  const wp = await newPage(kc)
  const vcdp = CHROME && (await kc.newCDPSession(wp))
  /** A virtual authenticator: a security key over USB (hmac-secret), or the computer's own (PRF). */
  const authenticator = async (platform) =>
    (
      await vcdp.send('WebAuthn.addVirtualAuthenticator', {
        options: { protocol: 'ctap2', ctap2Version: 'ctap2_1', transport: platform ? 'internal' : 'usb', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, ...(platform ? { hasPrf: true } : { hasHmacSecret: true }), automaticPresenceSimulation: true },
      })
    ).authenticatorId
  let yubi, touchId
  if (vcdp) {
    await vcdp.send('WebAuthn.enable')
    yubi = await authenticator(false)
    touchId = await authenticator(true)
  }
  await signInHere(wp)
  await wp.locator('.row').first().waitFor()
  check(!(await wp.getByRole('button', { name: /^Use (a passkey|my security key)/ }).count()), 'nothing offers a key before one is added')
  await wp.getByRole('button', { name: 'Settings' }).click()
  await wp.getByRole('button', { name: /^alice on/ }).click()
  await wp.getByRole('heading', { name: 'Unlock with a passkey or security key' }).waitFor()
  await wp.locator('.signin-keys').getByText('needs only the password and Secret Key').waitFor()
  check(await wp.locator('.signin-keys').getByRole('button', { name: 'Add a security key' }).isVisible(), 'a copy on the server’s own address offers to add a sign-in key')
  await wp.setViewportSize({ width: 390, height: 844 })
  await wp.emulateMedia({ colorScheme: 'dark' })
  check(await wp.evaluate(() => document.documentElement.scrollWidth <= innerWidth), 'the account’s keys fit a phone’s width')
  await wp.setViewportSize({ width: 1280, height: 820 })
  await wp.emulateMedia({ colorScheme: 'light' })
  if (vcdp) {
    // A sign-in key: two touches, then the recovery codes, shown once.
    await wp.locator('.signin-keys').getByRole('button', { name: 'Add a security key' }).click()
    const sk = wp.locator('dialog[open]')
    await sk.getByLabel('Name for this key').fill('Blue key')
    await sk.getByLabel('Password for alice').fill('wrong password')
    await sk.getByRole('button', { name: 'Add key' }).click()
    await sk.getByText(/not this account.s password/).waitFor()
    check(!(await vcdp.send('WebAuthn.getCredentials', { authenticatorId: yubi })).credentials.length, 'a wrong password asks the key nothing')
    await sk.getByLabel('Password for alice').fill(LAST_PASSWORD)
    await sk.getByRole('button', { name: 'Add key' }).click()
    await wp.getByRole('heading', { name: 'Recovery codes', exact: true }).waitFor()
    const codes = await wp.locator('dialog[open] .codes li').allTextContents()
    check(codes.length === 10 && codes.every((c) => /^[a-z0-9]{5}(-[a-z0-9]{5}){3}$/.test(c)), 'adding the first sign-in key shows 10 recovery codes')
    await shot(wp, '27-recovery-codes')
    await wp.getByRole('button', { name: 'Done' }).click()
    await wp.locator('.signin-keys').getByText('10 recovery codes left').waitFor()
    check(await wp.locator('.signin-keys li', { hasText: 'Blue key' }).getByText('For localhost').isVisible(), 'the sign-in key is listed with its RP ID')

    // Another browser on this address signs in with the key itself (the trust it gets skips it next time).
    const nc = await browser.newContext({ viewport: { width: 390, height: 844 }, colorScheme: 'dark', isMobile: CHROME, hasTouch: true })
    const np = await newPage(nc)
    const ncdp = await nc.newCDPSession(np)
    await ncdp.send('WebAuthn.enable')
    const { authenticatorId: there } = await ncdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', ctap2Version: 'ctap2_1', transport: 'usb', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } })
    for (const c of (await vcdp.send('WebAuthn.getCredentials', { authenticatorId: yubi })).credentials) await ncdp.send('WebAuthn.addCredential', { authenticatorId: there, credential: c })
    await signInHere(np)
    await np.getByRole('heading', { name: 'Use your security key' }).waitFor()
    await shot(np, '28-phone-key-step-dark')
    await np.getByRole('button', { name: 'Use my security key' }).click()
    await np.locator('.row').first().waitFor()
    check(true, 'a copy on the server’s own address asks the sign-in key itself')
    await np.getByRole('button', { name: 'Vaults', exact: true }).click()
    await np.getByRole('button', { name: 'Settings' }).click()
    await np.getByRole('button', { name: /^alice on/ }).click()
    await np.locator('.signin-keys li', { hasText: 'Blue key' }).waitFor()
    check(await np.evaluate(() => document.documentElement.scrollWidth <= innerWidth), 'the sign-in keys fit a phone’s width')
    await np.waitForTimeout(500) // the side menu's slide
    await shot(np, '29-keys-phone-dark')
    await nc.close()

    // Direct-only, new codes, and removing the last key turns it all off.
    await wp.getByLabel('Refuse sign-ins approved on the server’s page').click()
    await wp.locator('dialog[open]').getByLabel('Password for alice').fill(LAST_PASSWORD)
    await wp.locator('dialog[open]').getByRole('button', { name: 'Continue' }).click()
    await wp.getByText('Sign-ins approved on the server’s page are refused now.').waitFor()
    check(await wp.getByLabel('Refuse sign-ins approved on the server’s page').isChecked(), 'the approval page can be refused')
    await wp.getByRole('button', { name: 'New recovery codes' }).click()
    await wp.locator('dialog[open]').getByLabel('Password for alice').fill(LAST_PASSWORD)
    await wp.locator('dialog[open]').getByRole('button', { name: 'Continue' }).click()
    await wp.getByRole('heading', { name: 'Recovery codes', exact: true }).waitFor()
    const fresh = await wp.locator('dialog[open] .codes li').allTextContents()
    check(fresh.length === 10 && !fresh.some((c) => codes.includes(c)), `new recovery codes replace the old ones (${fresh.length}: ${fresh[0]} / ${codes[0]})`)
    await wp.locator('dialog[open]').getByRole('button', { name: 'Copy', exact: true }).click()
    await wp.getByText('Copied. Paste them somewhere safe').waitFor()
    check((await wp.evaluate(() => navigator.clipboard.readText())) === fresh.join('\n'), 'the codes copy as lines')
    await wp.getByRole('button', { name: 'Done' }).click()
    await wp.getByRole('button', { name: 'Remove sign-in key Blue key' }).click()
    await wp.locator('dialog[open]').getByText('It’s the last one').waitFor()
    await wp.locator('dialog[open]').getByLabel('Password for alice').fill(LAST_PASSWORD)
    await wp.locator('dialog[open]').getByRole('button', { name: 'Continue' }).click()
    await wp.locator('.signin-keys').getByText('needs only the password and Secret Key').waitFor()
    check(!(await wp.getByLabel('Refuse sign-ins approved on the server’s page').count()), 'removing the last sign-in key turns the requirement off')

    // A security key that unlocks: its own session, which locking leaves alone.
    const unlockKeys = wp.locator('.unlock-keys')
    await unlockKeys.getByRole('button', { name: 'Add a security key' }).click()
    await unlockKeys.getByLabel('Name for this key').fill('YubiKey')
    await unlockKeys.getByLabel('Password for alice').fill(LAST_PASSWORD)
    await unlockKeys.getByRole('button', { name: 'Add key' }).click()
    await unlockKeys.locator('li', { hasText: 'YubiKey' }).waitFor()
    await wp.locator('.devices').getByText('Web app in Chrome (security key: YubiKey)').waitFor()
    check(true, 'the key signs in for a session of its own')
    const withKey = sessions()
    await wp.getByRole('button', { name: 'Lock', exact: true }).click()
    await wp.getByRole('button', { name: 'Use my security key' }).waitFor()
    await shot(wp, '30-unlock-with-key')
    for (let i = 0; i < 50 && sessions() !== withKey - 1; i++) await wp.waitForTimeout(100)
    check(sessions() === withKey - 1, 'locking ends the password’s session, not the key’s')
    await wp.getByRole('button', { name: 'Use my security key' }).click()
    await wp.locator('.row').first().waitFor()
    check(true, 'the security key unlocks')
    // Reloading locks, and its logout as the page goes leaves the key's session alone.
    await wp.reload()
    await wp.getByRole('button', { name: 'Use my security key' }).click()
    await wp.locator('.row').first().waitFor()
    check(sessions() === withKey - 1, 'reloading leaves the key’s session, which unlocks again')
    const stored = await wp.evaluate(() => new Promise((ok) => (indexedDB.open('plaintext').onsuccess = (e) => (e.target.result.transaction('kv').objectStore('kv').get('accounts').onsuccess = (g) => ok(JSON.stringify(g.target.result))))))
    check(!stored.includes(LAST_PASSWORD) && /"sealed"/.test(stored) && /"salt"/.test(stored), 'only sealed copies are kept')

    // Its session ended (signed out from Devices): the password renews it under the same key.
    await wp.getByRole('button', { name: 'Settings' }).click()
    await wp.getByRole('button', { name: /^alice on/ }).click()
    await wp.locator('.unlock-keys li', { hasText: 'unlocked with it now' }).waitFor()
    await wp.getByRole('button', { name: 'Lock', exact: true }).click()
    await wp.getByLabel('Password', { exact: true }).fill(LAST_PASSWORD)
    await wp.getByRole('button', { name: 'Unlock' }).click()
    await wp.locator('.row').first().waitFor()
    await wp.getByRole('button', { name: 'Settings' }).click()
    await wp.getByRole('button', { name: /^alice on/ }).click()
    await wp.getByRole('button', { name: 'Sign out Web app in Chrome (security key: YubiKey)' }).click()
    await wp.getByText('Signed out Web app in Chrome (security key: YubiKey).').waitFor()
    await wp.getByRole('button', { name: 'Lock', exact: true }).click()
    const made = (await vcdp.send('WebAuthn.getCredentials', { authenticatorId: yubi })).credentials.length
    await wp.getByRole('button', { name: 'Use my security key' }).click()
    await wp.getByText('This key’s session for alice').waitFor()
    check(await wp.getByRole('button', { name: 'Renew with the password' }).isVisible() && !(await wp.getByRole('button', { name: 'Unlock', exact: true }).isVisible()), 'an ended key session asks for the password, which then renews it')
    await wp.getByLabel('Password', { exact: true }).fill(LAST_PASSWORD)
    await wp.getByLabel('Password', { exact: true }).press('Enter')
    await wp.locator('.row').first().waitFor()
    check((await vcdp.send('WebAuthn.getCredentials', { authenticatorId: yubi })).credentials.length === made, 'an ended key session is renewed with the password, under the same key')

    // A passkey of the computer's own, then removing the key it was unlocked with locks.
    await wp.getByRole('button', { name: 'Settings' }).click()
    await wp.getByRole('button', { name: /^alice on/ }).click()
    await unlockKeys.getByRole('button', { name: 'Add a passkey' }).click()
    check((await unlockKeys.getByLabel('Name for this key').inputValue()) === 'Passkey', 'a passkey is named for what it is')
    await unlockKeys.getByLabel('Password for alice').fill(LAST_PASSWORD)
    await unlockKeys.getByRole('button', { name: 'Add a passkey' }).last().click()
    await unlockKeys.locator('li', { hasText: 'Passkey' }).waitFor()
    await shot(wp, '31-unlock-keys')
    check((await vcdp.send('WebAuthn.getCredentials', { authenticatorId: touchId })).credentials.length === 1, 'the passkey is the computer’s own')
    await wp.getByRole('button', { name: 'Remove security key YubiKey' }).click()
    await wp.getByRole('heading', { name: 'Unlock Plaintext' }).waitFor()
    check(wp.dialogs.at(-1).includes('removing it locks alice now'), 'removing the key it’s unlocked with says it locks, and does')
    await wp.getByRole('button', { name: 'Use a passkey' }).click()
    await wp.locator('.row').first().waitFor()
    check(true, 'the passkey still unlocks')
    // The account's first sign-in key, added while unlocked with the password: the passkey's session came
    // without this browser's new trust, so it renews once; a second sign-in key then moves it along.
    const addSigninKey = async (keyName) => {
      await wp.getByRole('button', { name: 'Settings' }).click()
      await wp.getByRole('button', { name: /^alice on/ }).click()
      await wp.locator('.signin-keys').getByRole('button', { name: 'Add a security key' }).click()
      await wp.locator('dialog[open]').getByLabel('Name for this key').fill(keyName)
      await wp.locator('dialog[open]').getByLabel('Password for alice').fill(LAST_PASSWORD)
      await wp.locator('dialog[open]').getByRole('button', { name: 'Add key' }).click()
      await wp.locator('.signin-keys li', { hasText: keyName }).waitFor()
      if (await wp.getByRole('heading', { name: 'Recovery codes', exact: true }).count()) await wp.getByRole('button', { name: 'Done' }).click()
      await wp.getByRole('button', { name: 'Lock', exact: true }).click()
    }
    await wp.getByRole('button', { name: 'Lock', exact: true }).click()
    await wp.getByLabel('Password', { exact: true }).fill(LAST_PASSWORD)
    await wp.getByRole('button', { name: 'Unlock' }).click()
    await wp.locator('.row').first().waitFor()
    await addSigninKey('Green key')
    await wp.getByRole('button', { name: 'Use a passkey' }).click()
    await wp.getByText('needs your password once more').waitFor()
    await wp.getByLabel('Password', { exact: true }).fill(LAST_PASSWORD)
    await wp.getByLabel('Password', { exact: true }).press('Enter')
    await wp.locator('.row').first().waitFor()
    check(true, 'a key whose session came before this browser’s trust renews once with the password')
    // Another security key: the one plugged in so far is added already.
    await vcdp.send('WebAuthn.removeVirtualAuthenticator', { authenticatorId: yubi })
    yubi = await authenticator(false)
    await addSigninKey('Red key')
    await wp.getByRole('button', { name: 'Use a passkey' }).click()
    await wp.locator('.row').first().waitFor()
    check(true, 'a later sign-in key keeps the keys’ sessions trusted, with no renewal')
    // Signing out ends the passkey's session too.
    const before = sessions()
    await wp.getByRole('button', { name: 'Settings' }).click()
    await wp.getByRole('button', { name: /^alice on/ }).click()
    await wp.getByRole('button', { name: 'Sign out of this account' }).click()
    await wp.getByRole('heading', { name: 'Welcome to Plaintext' }).waitFor()
    for (let i = 0; i < 50 && sessions() !== before - 1; i++) await wp.waitForTimeout(100)
    check(sessions() === before - 1, 'signing out ends the key’s session')
  }
  await kc.close()
  for (let i = errors.length - 1; i >= 0; i--) if (/net::ERR_FAILED|Failed to fetch|Load failed|access control|status of 401|CORS request did not succeed/i.test(errors[i])) errors.splice(i, 1)

  check(!errors.length, `no errors in the console${errors.length ? `: ${errors.join(' | ')}` : ''}`)
} catch (e) {
  failures++
  log('FAIL', e.message)
  for (const [i, p] of browser.contexts().flatMap((c) => c.pages()).entries()) await shot(p, `failure-${i}`).catch(() => {})
} finally {
  await browser.close()
  rmSync(cliHome, { recursive: true, force: true }) // it holds alice's Secret Key
}
if (failures) {
  log(`${failures} failed`)
  process.exit(1)
}
log('all passed')

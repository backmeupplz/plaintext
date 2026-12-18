// The web app's main flows in one browser, against a fresh server (see run.sh).
//   node flows.mjs chrome|firefox|webkit <server> <shots dir> <the app on another origin> <docs/ as GitHub Pages serves it>
import { chromium, firefox, webkit } from 'playwright-core'
import { closeSync, ftruncateSync, mkdirSync, mkdtempSync, openSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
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
/** A real 1Password export (the client's test fixture): 7 items in Personal, an archived one in Shared, and a picture. */
const PUX = zip({
  'export.data': readFileSync(new URL('../../client/tests/fixtures/export.data', import.meta.url)),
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
const ctx = await browser.newContext({ viewport: { width: 1280, height: 820 }, ...(CHROME && { permissions: ['clipboard-read', 'clipboard-write'] }) })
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
  await page.getByLabel('Username').fill('alice')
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
  // N makes a new item, unless you're typing (the search has the focus at first).
  await page.locator('.row').first().focus()
  await page.keyboard.press('n')
  await page.getByRole('heading', { name: 'New item' }).waitFor()
  const ed = page.locator('form.editor')
  const generatedItemPw = await ed.getByLabel('Password', { exact: true }).inputValue()
  check(generatedItemPw.length >= 16, 'a new login starts with a generated password')
  await ed.getByLabel('Title').fill('GitHub')
  await ed.getByLabel('Username').fill('alice@example.com')
  await ed.getByLabel('Website 1').fill('https://github.com')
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
  await ed.getByRole('textbox', { name: 'Number', exact: true }).fill('4111 1111 1111 1234')
  // Its notes hidden until revealed (UI.md "Item detail").
  await ed.getByLabel('Notes', { exact: true }).fill('Bank hotline 0800 555 0199')
  await ed.getByLabel('Hide notes until revealed').check()
  await page.getByRole('button', { name: 'Save' }).click()
  await page.locator('.row', { hasText: '•••• 1234' }).waitFor()
  check(true, 'a card shows its last four digits')
  await page.locator('.item h2', { hasText: 'Visa' }).waitFor()
  const item = page.locator('.item')
  check(!(await item.getByText('0800 555 0199').count()), 'hidden notes show as dots')
  await item.getByRole('button', { name: 'Show notes' }).click()
  check(await item.getByText('Bank hotline 0800 555 0199').isVisible(), 'Show reveals hidden notes')
  await item.getByRole('button', { name: 'Hide notes' }).click()
  check(!(await item.getByText('0800 555 0199').count()), 'and Hide hides them again')

  // ---------- Attachments (UI.md "Item detail") ----------
  const files = `${shots}/files`
  mkdirSync(files, { recursive: true })
  /** Download an attachment from its row: the file's bytes, as the browser saved them. */
  const fetched = async (p, file) => {
    const [d] = await Promise.all([p.waitForEvent('download'), p.locator('.files li', { hasText: file }).getByRole('button', { name: `Download ${file}` }).click()])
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
  await page.getByText('Attached big.bin.').waitFor({ timeout: 300_000 })
  const back = await fetched(page, 'big.bin')
  const sha256 = (b) => createHash('sha256').update(b).digest('hex')
  check(back.length === MAX && sha256(back) === sha256(big), 'a 64 MB attachment goes up and comes back whole')
  const fd = openSync(`${files}/huge.bin`, 'w')
  ftruncateSync(fd, MAX + 1)
  closeSync(fd)
  await pick.setInputFiles(`${files}/huge.bin`)
  await page.getByText('huge.bin is too big: attachments can be up to 64 MB.').waitFor()
  check(!(await page.locator('.files li', { hasText: 'huge.bin' }).count()), 'a file over 64 MB is refused before it’s read')
  await page.locator('.files li', { hasText: 'big.bin' }).getByRole('button', { name: 'Remove big.bin' }).click()
  await page.locator('.files li', { hasText: 'big.bin' }).waitFor({ state: 'detached' })
  check(page.dialogs.at(-1)?.startsWith('Remove big.bin?') && (await page.locator('.files li').count()) === 1, 'an attachment comes off after asking')
  await shot(page, '05-attachments')
  // Locking cuts an upload off: unlocking doesn't wait for it, and nothing after the lock names the file.
  // Chrome's uplink slowed to 1 MB/s, so the lock surely comes mid-upload (WebKit has no throttling).
  const cdp = CHROME && (await ctx.newCDPSession(page))
  if (cdp) await cdp.send('Network.emulateNetworkConditions', { offline: false, latency: 0, downloadThroughput: -1, uploadThroughput: 1 << 20 })
  await pick.setInputFiles(`${files}/big.bin`)
  await page.getByText('Attaching big.bin…').waitFor()
  if (cdp) await page.waitForTimeout(2000)
  await page.getByRole('button', { name: 'Lock', exact: true }).click()
  await page.getByLabel('Password', { exact: true }).fill(PASSWORD)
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
  await page.locator('.files li', { hasText: 'receipt.txt' }).waitFor()
  if (cdp) check(!(await page.locator('.files li', { hasText: 'big.bin' }).count()), 'an upload the lock cut off isn’t attached')
  // On a fast machine it may have gone up before the lock.
  if (await page.locator('.files li', { hasText: 'big.bin' }).count()) {
    await page.getByRole('button', { name: 'Remove big.bin' }).click()
    await page.locator('.files li', { hasText: 'big.bin' }).waitFor({ state: 'detached' })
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
  await page.getByRole('button', { name: 'Edit' }).click()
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
  await page.getByText('Nothing matches “git”.').waitFor()
  check(true, 'Recently Deleted deletes for good')
  await page.getByRole('button', { name: 'All items' }).click()
  await page.getByRole('searchbox').fill('')

  // The admin's account has no plan, so Settings says nothing about plans.
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  await page.locator('.settings[data-plans]').waitFor()
  check(!(await page.getByText('Plan:').count()) && !(await page.getByRole('link', { name: /Subscribe/ }).count()), 'an account without a plan shows nothing about plans')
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
  await page.getByRole('button', { name: 'Watchtower' }).click()
  await page.getByRole('heading', { name: 'Watchtower' }).waitFor()
  const stat = async (label) => (await page.locator('.stats li', { hasText: label }).locator('strong').textContent()).trim()
  check((await stat('Weak')) === '2' && (await stat('Reused')) === '2' && (await stat('Breached')) === '–', 'Watchtower counts the weak and reused passwords, and no breaches before the check is on')
  check(+(await stat('Unsecured')) >= 1 && (await page.locator('.watch-group', { hasText: 'Unsecured websites' }).getByText('Shop').isVisible()), 'a login on plain http:// is unsecured')
  check(await page.locator('.watch-group', { hasText: 'Reused passwords' }).getByText('Used in 1 other item').first().isVisible(), 'a reused password says how many other items share it')
  check(!asked.length, 'nothing goes to Have I Been Pwned until the breach check is turned on')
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
  await page.locator('.watch-group', { hasText: 'Breached' }).waitFor()
  check((await stat('Breached')) === '2', 'after unlocking, the breach check runs again on its own')
  await page.getByLabel('Check for breached passwords').uncheck()
  asked.length = 0
  hibpUp = false
  await page.getByLabel('Check for breached passwords').check()
  await page.getByRole('button', { name: 'Try again' }).waitFor()
  check(await page.getByText('Have I Been Pwned isn’t answering right now').isVisible(), 'a breach check that couldn’t finish says so, with Try again')
  // The failed request, as the browser reports it.
  for (let i = errors.length - 1; i >= 0; i--) if (errors[i].includes('status of 503')) errors.splice(i, 1)
  hibpUp = true
  asked.length = 0
  await page.getByRole('button', { name: 'Try again' }).click()
  await page.locator('.watch-group', { hasText: 'Breached' }).getByText('Seen in 42 breaches').first().waitFor()
  check((await stat('Breached')) === '2', 'the breach check finds both items with that password')
  check(asked.length > 0 && asked.every((u) => /^https:\/\/api\.pwnedpasswords\.com\/range\/[0-9A-F]{5}$/.test(u)), `only 5 characters of each hash leave the browser (${asked.length} requests)`)
  check(new Set(asked).size === asked.length, 'each password is asked about once')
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
  const kept = page.locator('.history', { hasText: 'Password history' }) // not Earlier versions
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
    (await notes.getByText('appeared in 42 data breaches').isVisible()) && (await notes.getByText('easy to guess').isVisible()) && (await notes.getByText('doesn’t use https').isVisible()) && !(await notes.getByText('reused').count()),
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
  // WebKit drops a closing page's logout while requests are routed.
  await page.unroute('https://api.pwnedpasswords.com/**')

  // ---------- Locking ----------
  await page.getByRole('button', { name: 'Lock', exact: true }).click()
  await page.getByRole('heading', { name: 'Unlock Plaintext' }).waitFor()
  check(await page.getByText(`alice on ${HOST}`).isVisible(), 'the lock screen names the account')
  await page.getByLabel('Password', { exact: true }).fill('wrong password')
  await page.getByRole('button', { name: 'Unlock' }).click()
  await page.locator('.error:not(:empty)').waitFor()
  check(true, 'a wrong password is refused')
  await page.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await page.getByRole('button', { name: 'Unlock' }).click()
  await page.locator('.row', { hasText: 'Visa' }).waitFor()
  check(true, 'unlocking brings the items back')
  // The logout a closing page sends outlives it, out of Playwright's sight: count the server's sessions instead.
  const before = sessions()
  await page.reload()
  await page.getByRole('heading', { name: 'Unlock Plaintext' }).waitFor()
  for (let i = 0; i < 30 && sessions() >= before; i++) await page.waitForTimeout(100)
  check(sessions() === before - 1, 'reloading locks, and ends the session on the server as the page goes')

  // One tab at a time. A change still being saved when the other tab takes over (its push failing,
  // as offline) isn't kept in this tab's copies, and the person is told.
  await page.getByLabel('Password', { exact: true }).fill(PASSWORD)
  await page.getByRole('button', { name: 'Unlock' }).click()
  await page.locator('.row', { hasText: 'Visa' }).click()
  await page.getByRole('button', { name: 'Edit' }).click()
  await ed.getByLabel('Title').fill('Visa, changed while taken over')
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
  await page.getByText('the change may not have been kept').waitFor()
  check(true, 'a change the other tab took over from is said to be maybe not kept, not saved')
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
  check((await phone.locator('.row').count()) === 4, 'the other browser has the same items')
  await shot(phone, '06-phone-list-dark')
  await phone.locator('.row', { hasText: 'Visa' }).click()
  await phone.locator('.item h2', { hasText: 'Visa' }).waitFor()
  check(!(await phone.locator('.pane').isVisible()), 'on a phone an item takes the whole screen')
  check((await fetched(phone, 'receipt.txt')).toString() === 'paid in full', 'another browser downloads the attachment')
  await shot(phone, '07-phone-detail-dark')
  await phone.getByRole('button', { name: 'Back to the list' }).click()
  await phone.getByRole('button', { name: 'Vaults' }).click()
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
    const menu = phone.getByRole('button', { name: 'Vaults' })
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
  const plan = phone.locator('.plan')
  /** Seconds since the epoch at a local time `days` days from today (the app counts local calendar days). */
  const localDay = (days, h, m = 0, s = 0) => {
    const d = new Date()
    return Math.floor(new Date(d.getFullYear(), d.getMonth(), d.getDate() + days, h, m, s) / 1000)
  }
  // A trial with two weeks left: its end, the days left and where to pay, naming the account.
  sql(`INSERT INTO plans(account_id, name, quota, until) SELECT id, 'trial', NULL, ${localDay(14, 12)} FROM accounts WHERE username = 'alice'`)
  await relock()
  await settings()
  await plan.getByText('Trial, until').waitFor()
  check(await plan.getByText('14 days left').isVisible(), 'a trial says how many days are left')
  const subscribe = plan.getByRole('link', { name: 'Subscribe at buy.stripe.com' })
  const href = await subscribe.getAttribute('href')
  check(href.startsWith(`${CHECKOUT}?client_reference_id=`) && (await subscribe.getAttribute('target')) === '_blank' && (await subscribe.getAttribute('rel')).includes('noopener'), 'Subscribe opens the Stripe page naming the account, in a new tab')
  check(!(await plan.getByText('read-only').count()), 'a current plan isn’t read-only')
  await shot(phone, '09-phone-plan-trial-dark')
  /** The plan line once the trial ends at `until` (null: no end), after the next sync. */
  const trialLine = async (until) => {
    sql(`UPDATE plans SET until = ${until}`)
    await phone.getByRole('button', { name: 'Back', exact: true }).click()
    await phone.getByRole('heading', { name: 'Settings' }).waitFor({ state: 'detached' })
    await relock()
    await settings()
    return (await plan.locator('p').first().textContent()).trim()
  }
  check((await trialLine(localDay(1, 12))).endsWith('· 1 day left'), 'a trial ending tomorrow has 1 day left')
  // In the last minutes of the day the plan could end before the sync; tomorrow's run checks it.
  if (new Date().getHours() * 60 + new Date().getMinutes() < 23 * 60 + 58) check((await trialLine(localDay(0, 23, 59, 59))).endsWith('· ends today'), 'a trial ending today says so')
  check((await trialLine('NULL')) === 'Plan: Trial', 'a trial without an end shows just its name')
  // Lapsed by the server's clock: read-only on the banner and in Settings, and still offered the checkout.
  sql(`UPDATE plans SET until = CAST(strftime('%s', 'now') AS INTEGER) - 86400`)
  await phone.getByRole('button', { name: 'Back', exact: true }).click()
  await phone.getByRole('heading', { name: 'Settings' }).waitFor({ state: 'detached' })
  await relock()
  check(await phone.locator('.banner').getByText('read-only until the plan is renewed').isVisible(), 'sync says the account is read-only on the banner')
  await settings()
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
  check(await phone.getByRole('button', { name: 'Back', exact: true }).isVisible(), 'on a tablet, Settings has a way back')
  await phone.keyboard.press('Escape')
  await phone.locator('.row', { hasText: 'Visa' }).waitFor()
  check(!(await phone.getByRole('heading', { name: 'Settings' }).count()), 'Esc leaves Settings')
  // Paid through Stripe (a subscription the webhook recorded): Manage opens Stripe's portal, and Subscribe goes.
  sql(`UPDATE plans SET name = 'personal', until = ${localDay(30, 12)}`)
  sql(`INSERT INTO billing(customer, account_id, until) SELECT 'cus_webapp', id, ${localDay(30, 12)} FROM accounts WHERE username = 'alice'`)
  await relock()
  await settings()
  const manage = plan.getByRole('link', { name: 'Manage subscription at billing.stripe.com' })
  await manage.waitFor()
  check((await manage.getAttribute('href')) === PORTAL && (await manage.getAttribute('target')) === '_blank' && !(await plan.getByText('Subscribe at').count()), 'a plan paid through Stripe offers Manage subscription, at Stripe’s portal')
  await phone.getByRole('button', { name: 'Back', exact: true }).click()
  // Gone again, so the flows below can write: nothing about plans after the next sync.
  sql(`DELETE FROM billing`)
  sql(`DELETE FROM plans`)
  await relock()
  await settings()
  check(!(await phone.getByText('Plan:').count()) && !(await phone.locator('.banner').getByText('read-only').count()), 'without a plan, nothing about plans is left')

  // ---------- Import and export (UI.md "Import / Export") ----------
  await phone.emulateMedia({ colorScheme: 'dark' })
  await phone.setViewportSize({ width: 390, height: 844 })
  const sheetOf = (title) => phone.locator('dialog[open]', { has: phone.getByRole('heading', { name: title }) })
  const imp = sheetOf('Import')
  /** Settings, unless it's open already. */
  const inSettings = async () => (await phone.locator('.settings').count()) || settings()
  const importFile = async (format, into, file) => {
    await inSettings()
    await phone.getByRole('button', { name: 'Import…' }).click()
    await imp.getByLabel('From').selectOption(format)
    await imp.getByLabel('Into').selectOption({ label: into })
    await imp.getByLabel('File').setInputFiles(file)
  }
  // A 1PUX into vaults named as in the file: Personal is the default vault, Shared is made, the picture is uploaded.
  await importFile('1pux', 'Vaults with the same names', { name: 'export.1pux', mimeType: 'application/zip', buffer: PUX })
  check(!(await imp.getByLabel('Account').count()), 'one account: no account to choose')
  await shot(phone, '12-phone-import-dark')
  await imp.getByRole('button', { name: 'Import', exact: true }).click()
  await imp.getByText('Imported 8 items.').waitFor()
  check(await imp.getByText('1Password’s export file doesn’t include passkeys').isVisible() && (await imp.getByText('Delete the export file now').isVisible()), 'a 1PUX import says passkeys don’t come along and to delete the file')
  await shot(phone, '13-phone-imported-dark')
  await imp.getByRole('button', { name: 'Done' }).click()
  await phone.getByRole('button', { name: 'Back', exact: true }).click()
  await phone.locator('.row', { hasText: 'KeePassXC Logo' }).click()
  await phone.getByText('keepassxc.png').waitFor()
  check(true, 'the 1PUX’s attachment came along')
  await phone.getByRole('button', { name: 'Back to the list' }).click()
  await side()
  await phone.locator('.side .nav', { hasText: 'Shared' }).waitFor({ timeout: 5000 }).catch(async () => log(await phone.locator('.side').innerText()))
  check(await phone.locator('.side .nav', { hasText: 'Shared' }).isVisible(), 'the file’s Shared vault was made')
  await phone.keyboard.press('Escape')
  // A file it can't read says why, and the sheet stays to try another.
  await importFile('bitwarden', 'Personal', { name: 'x.json', mimeType: 'application/json', buffer: Buffer.from('not json') })
  await imp.getByRole('button', { name: 'Import', exact: true }).click()
  await imp.getByText("Couldn't import that file: not JSON").waitFor()
  check(await imp.getByRole('button', { name: 'Import', exact: true }).isEnabled(), 'a file it can’t read is refused, and the sheet stays')
  await imp.getByRole('button', { name: 'Cancel' }).click()
  // A CSV into a chosen vault while the server can't be reached: kept here, said so, and sent with the next sync.
  const onServer = () => +sql('SELECT count(*) FROM items').toString()
  const stored = onServer()
  let releasePush
  const held = new Promise((r) => (releasePush = r))
  await phone.route(`${server}/v1/vaults/*`, async (r) => (r.request().method() === 'PUT' ? (await held, r.abort()) : r.continue()))
  await importFile('csv', 'Shared', { name: 'x.csv', mimeType: 'text/csv', buffer: Buffer.from('name,url,username,password\nMail,https://mail.example,me@example.com,s3cret\n') })
  const pushed = phone.waitForRequest((r) => r.url().includes('/v1/vaults/') && r.method() === 'PUT')
  await imp.getByRole('button', { name: 'Import', exact: true }).click()
  await pushed
  // While it runs, Esc (twice: Chrome lets the second one through) leaves the sheet open for the result.
  await phone.keyboard.press('Escape')
  await phone.keyboard.press('Escape')
  await phone.waitForTimeout(200) // a close comes as its own event, after the key
  check(await imp.isVisible(), 'the sheet stays while the import runs, even after Esc twice')
  releasePush()
  await imp.getByText('Imported 1 item.').waitFor()
  check(await imp.getByText('go to the server with the next sync').isVisible() && (await imp.getByText('Don\'t import this file again').isVisible()), 'a push that failed is said, with not to import the file again')
  check(onServer() === stored, 'the import that couldn’t reach the server is only in this browser')
  await phone.unroute(`${server}/v1/vaults/*`)
  for (let i = errors.length - 1; i >= 0; i--) if (/net::ERR_FAILED|Failed to fetch|Load failed|cancelled/.test(errors[i])) errors.splice(i, 1)
  await imp.getByRole('button', { name: 'Done' }).click()
  await phone.keyboard.press('Escape') // out of Settings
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
  await cross.getByLabel('Username').fill('carol')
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
  await cross.locator('.row').first().focus()
  await cross.keyboard.press('n')
  await cross.locator('form.editor').getByLabel('Title').fill('Saved across origins')
  await cross.locator('form.editor').getByLabel('One-time code').fill('GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ')
  await cross.getByRole('button', { name: 'Save' }).click()
  await cross.locator('.item h2', { hasText: 'Saved across origins' }).waitFor()
  check(true, 'an app on another origin signs in and saves through CORS')

  // Another browser has the item open when this one changes it; after its background sync, Edit there
  // must start from that change, not from the copy drawn before it (a save writes every field back).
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
  await cross.getByRole('button', { name: 'Edit' }).click()
  await cross.locator('form.editor').getByLabel('Username').fill('changed-elsewhere')
  await cross.getByRole('button', { name: 'Save' }).click()
  await cross.locator('.item', { hasText: 'changed-elsewhere' }).waitFor()
  await d2.clock.fastForward('05:01')
  await d2.locator('.item', { hasText: 'changed-elsewhere' }).waitFor()
  check(true, 'a sync redraws the item that’s open when another device changed it')
  await d2.getByRole('button', { name: 'Edit' }).click()
  await d2.locator('form.editor').getByLabel('Title').fill('Saved across origins, renamed')
  await d2.getByRole('button', { name: 'Save' }).click()
  await d2.locator('.item h2', { hasText: 'renamed' }).waitFor()
  check(await d2.locator('.item', { hasText: 'changed-elsewhere' }).isVisible(), 'editing after a sync keeps the other device’s change')
  // Changed on another device while the editor is open: Save asks before writing over that change.
  check(!d2.dialogs.length, 'a save with nothing changed underneath asks nothing')
  await d2.getByRole('button', { name: 'Edit' }).click()
  await cross.clock.fastForward('05:01') // its copy catches up with the rename first, so its own change wins
  await cross.locator('.item h2', { hasText: 'renamed' }).waitFor()
  await cross.getByRole('button', { name: 'Edit' }).click()
  await cross.locator('form.editor').getByLabel('Title').fill('Changed again')
  await cross.getByRole('button', { name: 'Save' }).click()
  await cross.locator('.item h2', { hasText: 'Changed again' }).waitFor()
  await d2.clock.fastForward('05:01')
  await d2.locator('.row', { hasText: 'Changed again' }).waitFor() // the list behind the editor synced
  await d2.locator('form.editor').getByLabel('Username').fill('from-the-editor')
  await d2.getByRole('button', { name: 'Save' }).click()
  await d2.locator('.item', { hasText: 'from-the-editor' }).waitFor()
  check(d2.dialogs.some((m) => m.includes('changed on another device')), 'saving an item another device changed under the editor asks first')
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
  await kp.getByLabel('Username').fill('dana')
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
  await ap.getByRole('button', { name: 'Scan a sign-in code' }).click()
  await ap.getByLabel('Or paste the code').fill('not a code')
  await ap.getByRole('button', { name: 'Continue' }).last().click()
  await ap.getByText('That isn’t a Plaintext sign-in code').waitFor()
  check(true, 'a pasted text that isn’t a sign-in code is refused')
  await ap.getByRole('button', { name: 'Scan a sign-in code' }).click()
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
  await pp.getByRole('button', { name: 'Scan a sign-in code' }).click()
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

  // Earlier versions, and moving an item to the other account's vault.
  await ap.getByRole('button', { name: 'All items' }).click()
  await ap.locator('.row', { hasText: 'Visa' }).first().click()
  await ap.getByRole('button', { name: 'Edit' }).click()
  await ap.locator('form.editor').getByLabel('Title').fill('Visa renamed')
  await ap.getByRole('button', { name: 'Save' }).click()
  await ap.locator('.item h2', { hasText: 'Visa renamed' }).waitFor()
  await ap.getByText(/^Earlier versions/).click()
  await ap.getByRole('button', { name: /^Restore the version from/ }).first().click()
  await ap.locator('.item h2', { hasText: /^Visa$/ }).waitFor()
  check(true, 'an earlier version comes back, and the one it replaced is kept')
  await ap.getByRole('button', { name: 'Move', exact: true }).click()
  await shot(ap, '13-move')
  // dana's Personal, not the Account vault her signup made beside it.
  await ap.locator('dialog[open] .target', { hasText: `dana on ${new URL(elsewhere).host}` }).filter({ hasText: 'Personal' }).click()
  await ap.getByText('Moved to').waitFor()
  check((await ap.locator('.item p.muted').textContent()).startsWith('Personal') && (await ap.locator('.row', { hasText: 'Visa' }).count()) === 1, 'an item moves to another account’s vault, once')
  check((await fetched(ap, 'receipt.txt')).toString() === 'paid in full', 'a moved item’s attachment comes along')

  // Deleting dana: the password and the username typed out.
  await ap.getByRole('button', { name: 'Settings' }).click()
  await ap.getByRole('button', { name: /^dana on/ }).click()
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
  check(JSON.stringify((await na.getByLabel('Vault').locator('option').allTextContents()).sort()) === '["Deploy","Personal","Shared"]', 'New agent offers the vaults alice owns, never Account')
  await na.getByLabel('Name').fill('Deploy-Bot')
  await na.getByLabel('Vault').selectOption({ label: 'Deploy' })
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
  check((await bot.getByText('Deploy: can view, until').isVisible()) && (await bot.getByText('Not used yet').isVisible()), 'the list shows its vault, role, expiry, and that it hasn’t been used')
  // The agent reads the vault with its key (the CLI, as a script would): its last activity, and the vault's timeline.
  execFileSync(CLI, ['ls'], { env: cliEnv({ PLAINTEXT_SERVER: server, PLAINTEXT_AGENT_KEY: agentKey }), stdio: 'pipe', timeout: 60_000 })
  await ap.getByRole('button', { name: 'Settings', exact: true }).click()
  await ap.getByRole('button', { name: 'Open Agents' }).click()
  await bot.getByText(/^Last active/).waitFor()
  await ap.locator('.timeline li', { hasText: 'deploy-bot opened the vault' }).waitFor()
  check((await ap.locator('.timeline li', { hasText: 'alice changed who has access' }).count()) > 0, 'its read shows as its last activity and on the vault’s timeline, with alice’s change')
  await shot(ap, '17-agents')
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
  // A key on screen goes when Plaintext locks: here another tab takes it over.
  await ap.getByRole('button', { name: 'New agent' }).click()
  await na.getByLabel('Name').fill('ci')
  await na.getByRole('button', { name: 'Create' }).click()
  await keyBox.waitFor()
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
  await al.getByRole('button', { name: 'Settings', exact: true }).click()
  await al.getByRole('button', { name: /^alice on/ }).click()
  await al.locator('.fingerprint').waitFor()
  await al.getByRole('button', { name: 'Invite someone' }).click()
  const invite = (await al.locator('code.invite').textContent()).trim()
  check(invite.startsWith('plaintext:invite:') && invite.endsWith(`:${server}`) && (await al.locator('.people-box svg.qr').count()) === 1, 'an admin makes an invite, with its code')
  const bc = await browser.newContext({ viewport: { width: 390, height: 844 }, colorScheme: 'dark', isMobile: CHROME, hasTouch: true })
  const bp = await newPage(bc)
  await bp.goto(APP)
  await bp.getByRole('button', { name: 'Create account' }).click()
  await bp.getByRole('button', { name: 'Continue' }).click()
  await bp.getByLabel('Username').fill('bob')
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
    if (!(await bp.locator('.shell.side-open').count())) await bp.getByRole('button', { name: 'Vaults' }).click()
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

  // A new vault, shared with bob once he's verified by his scanned code.
  await al.getByRole('button', { name: 'New vault' }).click()
  await al.locator('dialog[open]').getByLabel('Name').fill('Family')
  await al.locator('dialog[open]').getByRole('button', { name: 'Create' }).click()
  await al.locator('.vault-bar', { hasText: 'Family' }).waitFor()
  check(await al.locator('.vault-bar').getByText('Can manage · 1 member').isVisible(), 'a new vault is yours to manage, with just you in it')
  await al.locator('.vault-bar').getByRole('button', { name: 'Share' }).click()
  const share = al.locator('dialog[open]')
  await share.getByLabel('Username').fill('nobody')
  await share.getByRole('button', { name: 'Find' }).click()
  await share.getByText('Nobody on').waitFor()
  check(!/false|null/.test(await share.locator('.found').textContent()), 'a name nobody has says so, and nothing stray')
  check(await share.getByRole('button', { name: 'Share', exact: true }).isDisabled(), 'Share waits until someone is found')
  await share.getByLabel('Username').fill('bob')
  await share.getByRole('button', { name: 'Find' }).click()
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
  await al.locator('.vault-bar').getByRole('button', { name: 'Members' }).click()
  const mem = al.locator('dialog[open]')
  await mem.locator('.people li', { hasText: 'bob' }).waitFor()
  check(await mem.locator('.people li', { hasText: 'bob' }).getByText('Verified').isVisible() && (await mem.locator('.people li', { hasText: 'bob' }).getByText('Can edit').isVisible()), 'members show bob’s role and that he’s verified')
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
  await al.locator('form.editor').getByLabel('Password', { exact: true }).fill('open-sesame-4711')
  await al.getByRole('button', { name: 'Save' }).click()
  await al.locator('.item h2', { hasText: 'Garage' }).waitFor()
  await al.locator('.item-actions').getByRole('button', { name: 'Share' }).click()
  const si = al.locator('dialog[open]')
  await si.getByLabel('Username').fill('bob')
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
  await shot(viewer, '23b-share-link-opened-dark')
  const again = await newPage(vctx)
  await again.goto(linkUrl.replace('https://getplaintext.org', pages))
  await again.getByRole('button', { name: 'Show the item' }).click()
  await again.getByText('This link has expired or was already used').waitFor()
  check(true, 'a one-view link opens once')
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

  // Removing bob replaces the key: his next sync drops the vault.
  await al.getByRole('button', { name: /^Family vault/ }).click()
  await al.locator('.vault-bar').getByRole('button', { name: 'Members' }).click()
  await mem.getByRole('button', { name: 'Remove bob' }).click()
  await al.getByText('Removed bob').waitFor()
  await mem.locator('.people li', { hasText: 'bob' }).waitFor({ state: 'detached' })
  check(al.dialogs.some((m) => m.includes('gets a new key')), 'removing someone says the key is replaced, and does it')
  await mem.getByRole('button', { name: 'Done' }).click()
  await brelock()
  await bside()
  await bp.getByRole('button', { name: /^Personal/ }).waitFor()
  check(!(await bp.getByRole('button', { name: /^Family vault/ }).count()), 'a removed member loses the vault')

  // Account (the account's own login): Members, no Share, and nothing stray (a false the DOM would write out).
  await al.getByRole('button', { name: /^Account/ }).click()
  await al.locator('.vault-bar', { hasText: 'Account' }).waitFor()
  check(!(await al.locator('.vault-bar').getByRole('button', { name: 'Share' }).count()) && !/false|null/.test(await al.locator('.vault-bar').textContent()), 'Account can’t be shared, and says nothing stray')
  // Leaving a vault of your own deletes it when nobody else uses it.
  await al.getByRole('button', { name: 'New vault' }).click()
  await al.locator('dialog[open]').getByLabel('Name').fill('Scratch')
  await al.locator('dialog[open]').getByRole('button', { name: 'Create' }).click()
  await al.locator('.vault-bar', { hasText: 'Scratch' }).waitFor()
  await al.locator('.vault-bar').getByRole('button', { name: 'Members' }).click()
  await al.locator('dialog[open]').getByRole('button', { name: 'Leave vault' }).click()
  await al.getByText('You left Scratch').waitFor()
  await al.getByRole('button', { name: /^Scratch/ }).waitFor({ state: 'detached' })
  check(al.dialogs.some((m) => m.startsWith('Leave Scratch?')), 'leaving asks first, then the vault is gone')

  // ---------- A team (UI.md "Team") ----------
  // Alice makes one; once it's paid for (behind the server's back, as Stripe's webhook would) she invites bob, who joins.
  await al.getByRole('button', { name: 'Settings', exact: true }).click()
  await al.getByRole('button', { name: /^alice on/ }).click()
  const team = al.locator('.team-box')
  await team.getByRole('button', { name: 'Make a team' }).click()
  await al.locator('dialog').getByLabel('Name').fill('Fam')
  await al.locator('dialog').getByLabel('People').fill('3')
  await al.getByRole('button', { name: 'Make team' }).click()
  await team.getByText('not paid for yet').waitFor()
  check(await team.getByText('Once it’s paid for, invite').isVisible(), 'a new team says to pay for it before inviting')
  sql(`UPDATE teams SET until = CAST(strftime('%s', 'now') AS INTEGER) + 30 * 86400, seats = 3`)
  sql(`UPDATE team_members SET covered_since = CAST(strftime('%s', 'now') AS INTEGER)`)
  const alTeam = async () => {
    await al.getByRole('button', { name: 'Back to Settings' }).click()
    await al.getByRole('button', { name: /^alice on/ }).click()
  }
  await alTeam()
  await team.getByText('3 seats paid for, paid until').waitFor()
  await team.getByRole('button', { name: 'Invite', exact: true }).click()
  await al.locator('dialog').getByLabel('Username').fill('Bob')
  await al.locator('dialog').getByRole('button', { name: 'Invite', exact: true }).click()
  await team.locator('li', { hasText: 'Invited' }).waitFor()
  check(await team.locator('li', { hasText: 'bob' }).getByText('Invited').isVisible(), 'the owner invites bob by username')
  await bside()
  await bp.getByRole('button', { name: 'Settings', exact: true }).click()
  await bp.getByRole('button', { name: /^bob on/ }).click()
  const bteam = bp.locator('.team-box')
  await bteam.getByText('alice’s team').waitFor()
  await bteam.getByRole('button', { name: 'Join' }).click()
  await bteam.getByText('You’re in alice’s team').waitFor()
  check(bp.dialogs.some((m) => m.startsWith('Join alice’s team Fam?')) && !(await bteam.locator('li').count()), 'bob joins, and sees the team but not its members')
  await shot(bp, '25-phone-team-member-dark')
  // The owner sees him joined and verified (they verified each other above), and removes him.
  await alTeam()
  const brow = team.locator('li', { hasText: 'bob' })
  await brow.getByText('Joined').waitFor()
  check(await brow.getByText('Verified').isVisible() && (await team.locator('li', { hasText: 'alice' }).getByText('You, the owner').isVisible()), 'the owner sees bob joined, verified')
  await team.getByRole('button', { name: 'Delete team' }).scrollIntoViewIfNeeded()
  await shot(al, '25-team-owner')
  // A team vault for him: made from Team, then shared from its Share sheet.
  await team.getByRole('button', { name: 'Team vault' }).click()
  await al.locator('dialog[open]').getByLabel('Name').fill('Fam vault')
  await al.locator('dialog[open]').getByRole('button', { name: 'Create' }).click()
  const tshare = al.locator('dialog[open]', { hasText: 'Access' })
  await tshare.getByLabel('Username').fill('bob')
  await tshare.getByRole('button', { name: 'Find' }).click()
  await tshare.locator('.found .verified').waitFor()
  await tshare.getByRole('button', { name: 'Share', exact: true }).click()
  await al.getByText(/bob can .* Fam vault now/).waitFor()
  check(true, 'a team vault is made and shared from Team')
  // Removing him offers that vault too, ticked: he's out of both, the vault with a new key.
  await alTeam()
  await brow.getByRole('button', { name: 'Remove bob' }).click()
  const rm = al.locator('dialog[open]')
  await rm.getByText('They keep the team’s cover').waitFor()
  check(await rm.getByLabel(/Also remove them from Fam vault/).isChecked(), 'removing offers the team’s vaults, ticked')
  await rm.getByRole('button', { name: 'Remove', exact: true }).click()
  await al.getByText('bob is out of your team and its vaults').waitFor()
  check(!(await team.locator('li', { hasText: 'bob' }).count()), 'the owner removes bob, from the team and its vault')
  await team.getByRole('button', { name: 'Delete team' }).click()
  await team.getByRole('button', { name: 'Make a team' }).waitFor()
  check(al.dialogs.some((m) => m.startsWith('Delete Fam?')), 'the owner deletes the team, asked first')

  // People: the admin sees bob, verified, and can disable him.
  await al.getByRole('button', { name: 'Settings', exact: true }).click()
  await al.getByRole('button', { name: /^alice on/ }).click()
  const people = al.locator('.people-box li', { hasText: 'bob' })
  await people.waitFor()
  check(await people.getByText('Verified').isVisible(), 'People lists bob, verified')
  await shot(al, '25-people')
  await people.getByRole('button', { name: 'Disable bob' }).click()
  await people.getByText('Disabled').waitFor()
  check(true, 'an admin disables someone')
  await al.emulateMedia({ colorScheme: 'dark' })
  await al.setViewportSize({ width: 390, height: 844 })
  await al.waitForTimeout(400)
  await shot(al, '26-phone-people-dark')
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
    await np.getByRole('button', { name: 'Vaults' }).click()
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

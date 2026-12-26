// The browser stores' 1280×800 screenshots in every language: the packaged extension, signed in to a fresh local
// server that the browser knows as https://vault.getplaintext.org, on a demo site it knows as http://shop.example,
// each screen framed with its headline from headlines.json. Writes shots/<language>/1-popup.png … 5-save.png.
//   npm ci --prefix extension/test/browsers
//   cargo build -p plaintext-server && python3 extension/package.py
//   CHROME_PATH=<Chrome for Testing> node extension/store/shots.mjs [language…]   (default: every language)
// Branded Chrome can't load an unpacked extension; `npx @puppeteer/browsers install chrome@stable` gets one that can.
import puppeteer from '../test/browsers/node_modules/puppeteer-core/lib/puppeteer/puppeteer-core.js'
import { execFileSync, spawn } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { createServer, connect } from 'node:net'
import { createServer as tlsServer } from 'node:tls'
import { tmpdir } from 'node:os'
import { fileURLToPath } from 'node:url'

const here = fileURLToPath(new URL('.', import.meta.url))
const root = `${here}../..`
const HEADLINES = JSON.parse(readFileSync(`${here}headlines.json`, 'utf8'))
const langs = process.argv.slice(2).length ? process.argv.slice(2) : Object.keys(HEADLINES)
const unknown = langs.filter((l) => !HEADLINES[l])
if (unknown.length) console.error(`no headlines for ${unknown.join(', ')} in headlines.json`), process.exit(2)
const font = `data:font/woff2;base64,${readFileSync(`${root}/docs/fonts/instrument-serif.woff2`).toString('base64')}`
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
// ponytail: a probed port could be taken before its server binds it; rerun if a server fails to start.
const free = () => new Promise((r) => { const s = createServer().listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => r(port)) }) })

// The server, the demo site, and a TLS front for the server with a throwaway certificate.
const tmp = mkdtempSync(`${tmpdir()}/plaintext-shots-`)
const [serverPort, sitePort, sitePort2, tlsPort] = [await free(), await free(), await free(), await free()]
const kids = [
  spawn(`${root}/target/debug/plaintext-server`, { env: { ...process.env, PLAINTEXT_ADDR: `127.0.0.1:${serverPort}`, PLAINTEXT_DB: `${tmp}/pt.db`, PLAINTEXT_URL: `https://vault.getplaintext.org,http://127.0.0.1:${serverPort}` }, stdio: 'ignore' }),
  spawn('node', [`${root}/extension/test/browsers/site.mjs`, sitePort, sitePort2], { stdio: 'ignore' }),
]
kids[0].on('error', () => (console.error('plaintext-server did not start: build it with cargo build -p plaintext-server'), process.exit(1)))
const stop = () => { kids.forEach((k) => k.kill()); rmSync(tmp, { recursive: true, force: true }) }
process.on('exit', stop)
for (const [sig, code] of [['SIGINT', 130], ['SIGTERM', 143], ['SIGHUP', 129]]) process.on(sig, () => process.exit(code))
execFileSync('openssl', ['req', '-x509', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:P-256', '-nodes', '-days', '1', '-subj', '/CN=vault.getplaintext.org',
  '-addext', 'subjectAltName=DNS:vault.getplaintext.org', '-keyout', `${tmp}/key.pem`, '-out', `${tmp}/cert.pem`], { stdio: 'ignore' })
const tls = tlsServer({ key: readFileSync(`${tmp}/key.pem`), cert: readFileSync(`${tmp}/cert.pem`) }, (s) => {
  const up = connect(serverPort, '127.0.0.1')
  s.on('error', () => up.destroy())
  up.on('error', () => s.destroy())
  s.pipe(up).pipe(s)
}).listen(tlsPort, '127.0.0.1')
for (let i = 0; ; i++) { // until the server answers
  if (await new Promise((r) => connect(serverPort, '127.0.0.1').on('connect', function () { this.end(); r(true) }).on('error', () => r(false)))) break
  if (i === 100) throw new Error('plaintext-server did not start: build it with cargo build -p plaintext-server')
  await sleep(100)
}
// The demo account (wasm/tests/extension.rs seed): logins for Demo shop on http://shop.example, GitHub and Google.
const seed = execFileSync('cargo', ['test', '-q', '-p', 'plaintext-wasm', '--test', 'extension', 'seed', '--', '--ignored', '--nocapture'],
  { cwd: root, env: { ...process.env, PLAINTEXT_SEED: `http://127.0.0.1:${serverPort}`, PLAINTEXT_SEED_SITE: 'http://shop.example', PLAINTEXT_SEED_LOGINS: '1' }, stdio: ['ignore', 'pipe', 'inherit'] }).toString()
const secretKey = seed.match(/^secret key (.+)$/m)?.[1]
if (!secretKey) throw new Error(`the seed printed no Secret Key:\n${seed}`)

// [file, the page behind (or none), the extension page in front, its crop height (null: down to its last line)]
const SHOTS = [['1-popup', 'site-filled', 'popup-site-first', 440], ['2-fill', 'site-filled', 'popup-item', 480],
  ['3-settings', null, 'settings', 860], ['4-generator', null, 'popup-generator', null], ['5-save', 'site-after-signup', 'popup-save-offer', 510]]

/** The raw screens in `lang`, as PNG buffers by name. */
async function capture(lang) {
  const browser = await puppeteer.launch({
    executablePath: process.env.CHROME_PATH, headless: true, enableExtensions: true, pipe: true, acceptInsecureCerts: true,
    args: ['--window-size=1200,900', `--lang=${lang}`, `--host-resolver-rules=MAP shop.example 127.0.0.1:${sitePort}, MAP vault.getplaintext.org 127.0.0.1:${tlsPort}`, '--ignore-certificate-errors'],
  })
  try {
    const raw = {}
    await browser.installExtension(`${root}/extension/dist/chrome`)
    const setup = await (await browser.waitForTarget((t) => t.url().endsWith('/setup.html'), { timeout: 15000 })).asPage()
    await setup.evaluate((l) => localStorage.setItem('plaintext-lang', l), lang) // Settings → Language
    // No list under the page's login field: next to a popup driven as a window of its own, it comes back half drawn.
    await setup.evaluate(() => chrome.storage.local.set({ autofill: { auto: false, picker: false } }))
    await setup.reload()
    await setup.emulateMediaFeatures([{ name: 'prefers-color-scheme', value: 'light' }])
    await setup.setViewport({ width: 800, height: 1400, deviceScaleFactor: 2 })
    await setup.type('#server', 'https://vault.getplaintext.org')
    await setup.type('#sk', secretKey)
    await setup.type('#pw', 'correct horse battery staple')
    await setup.click('#add-btn')
    await setup.waitForSelector('#accounts li button', { timeout: 60000 })
    await sleep(300)
    const top = await setup.$eval('#add', (e) => e.closest('section').getBoundingClientRect().top + scrollY)
    raw.settings = await setup.screenshot({ clip: { x: 0, y: top - 24, width: 800, height: 1060 } })

    let p
    const popup = async () => {
      await p?.close().catch(() => {}) // so the next popup.html target can't be the last one, still closing
      await setup.evaluate(async () => { const [t] = await chrome.tabs.query({ url: 'http://shop.example/*' }); await chrome.windows.create({ url: `popup.html?tab=${t.id}`, type: 'popup', width: 360, height: 600, focused: false }) })
      p = await (await browser.waitForTarget((t) => t.url().includes('/popup.html'), { timeout: 10000 })).asPage()
      await p.setViewport({ width: 360, height: 560, deviceScaleFactor: 2 })
      await p.emulateMediaFeatures([{ name: 'prefers-color-scheme', value: 'light' }])
      await p.waitForSelector('main > *', { timeout: 15000 })
      return p
    }
    const site = await browser.newPage()
    // In Arabic the popup sits on the page's left side, so the page's form moves right, as on an Arabic site.
    const sitePng = async () => (lang === 'ar' && (await site.addStyleTag({ content: 'body { max-width: 340px; margin-right: 24px }' })), site.screenshot())
    await site.setViewport({ width: 800, height: 600, deviceScaleFactor: 2 })
    await site.emulateMediaFeatures([{ name: 'prefers-color-scheme', value: 'light' }])
    await site.goto('http://shop.example/login')
    await site.bringToFront()
    await site.focus('[name=password]')
    await popup()
    await p.waitForSelector('.row')
    await sleep(300)
    raw['popup-site-first'] = await p.screenshot()
    await p.click('.row button.primary')
    await sleep(1000)
    raw['site-filled'] = await sitePng()
    await popup()
    await p.waitForSelector('.row')
    await p.click('.row .row-text')
    await p.waitForFunction(() => document.querySelector('.fields .label .small-text')?.textContent) // its code came
    raw['popup-item'] = await p.screenshot()

    await site.goto('http://shop.example/signup')
    await site.type('[name=email]', 'new@example.com')
    await site.focus('[name=pw1]')
    await popup()
    await p.waitForFunction(() => document.querySelector('.generated')?.textContent.length >= 20)
    raw['popup-generator'] = await p.screenshot()
    raw.heights = { 'popup-generator': await p.evaluate(() => Math.max(...[...document.querySelectorAll('main *')].map((e) => e.getBoundingClientRect().bottom)) + 16) }
    await p.click('.buttons .primary')
    await sleep(800)
    await site.bringToFront()
    await site.click('button[type=submit]')
    await site.waitForSelector('#got')
    await sleep(1500)
    raw['site-after-signup'] = await sitePng()
    await popup()
    await p.waitForSelector('.banner.offer', { timeout: 10000 })
    raw['popup-save-offer'] = await p.screenshot() // not saved, so every language starts from the same vault
    return raw
  } finally {
    await browser.close()
  }
}

const framer = await puppeteer.launch({ executablePath: process.env.CHROME_PATH, headless: true })
const page = await framer.newPage()
await page.setViewport({ width: 1280, height: 800 })
const html = (text) => text.replaceAll('&', '&amp;').replaceAll('<', '&lt;')
const url = (png) => `data:image/png;base64,${Buffer.from(png).toString("base64")}`
let overflow = 0
for (const lang of langs) {
  const raw = await capture(lang)
  mkdirSync(`${here}shots/${lang}`, { recursive: true })
  for (const [i, [name, behind, front, crop]] of SHOTS.entries()) {
    const height = crop ?? Math.ceil(raw.heights[front])
    if (crop == null && height > 560) overflow++, console.error(`${lang}/${name}: the popup's content is taller than the popup`)
    const [title, line] = HEADLINES[lang][i]
    const [width, rawWidth] = front === 'settings' ? [600, 800] : [360, 360]
    const shown = (height * width) / rawWidth // the capture's top `height` pixels, scaled to `width`
    await page.setContent(`<!doctype html><html lang="${lang}" dir="${lang === 'ar' ? 'rtl' : 'ltr'}"><style>
      @font-face { font-family: Serif; src: url(${font}); }
      body { margin: 0; width: 1280px; height: 800px; background: #f3f2ec; font-family: -apple-system, system-ui, sans-serif; display: flex; align-items: center; overflow: hidden; }
      .copy { width: 430px; margin-inline-start: 80px; }
      h1 { font-family: Serif, 'Iowan Old Style', Georgia, serif; font-weight: 400; font-size: 54px; line-height: 1.05; color: #141413; margin: 0 0 20px; text-wrap: balance; }
      :is(:lang(ar), :lang(hi), :lang(th)) h1 { line-height: 1.4; }
      :lang(ko) { word-break: keep-all; }
      :lang(ja) h1 { word-break: auto-phrase; }
      p { font-size: 21px; line-height: 1.45; color: #3a3a35; margin: 0; }
      .stage { position: relative; flex: 1; height: 100%; }
      .page { position: absolute; inset-inline-start: 30px; top: 110px; width: 640px; border-radius: 12px; box-shadow: 0 10px 40px #0002; background: #fff; overflow: hidden; }
      .page img { width: 100%; display: block; }
      .ext { position: absolute; inset-inline-end: 60px; top: ${behind ? 70 : (800 - shown) / 2}px; width: ${width}px; height: ${shown}px;
        border-radius: 12px; box-shadow: 0 16px 50px #0003; overflow: hidden; background: #fbfbf8; }
      .ext img { width: 100%; display: block; }
    </style><div class="copy"><h1>${html(title)}</h1><p>${html(line)}</p></div><div class="stage">
      ${behind ? `<div class="page"><img src="${url(raw[behind])}"></div>` : ''}<div class="ext"><img src="${url(raw[front])}"></div></div>`)
    await page.evaluate(() => document.fonts.ready)
    // A headline too long for its column, or with a word wider than it, would run under the screens or off the page.
    const over = await page.$eval('.copy', (c) => c.scrollWidth > c.clientWidth || c.getBoundingClientRect().height > 700 || [...c.querySelectorAll('h1, p')].some((e) => e.scrollWidth > e.clientWidth))
    if (over) overflow++, console.error(`${lang}/${name}: the headline doesn't fit`)
    await page.screenshot({ path: `${here}shots/${lang}/${name}.png` })
  }
  console.log(`${lang}: ${here}shots/${lang}/`)
}
await framer.close()
tls.close()
process.exit(overflow ? 1 : 0)

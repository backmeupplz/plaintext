// The WebAuthn PRF spike for #1015 (extension/test/prf) against virtual
// authenticators: does an extension page get PRF output, for which RP IDs, and
// what happens without user verification?
//   node prf.mjs chrome|firefox
// CHROME_PATH: Chrome for Testing. FIREFOX_PATH: Firefox. Prints one JSON report per RP ID.
import puppeteer from 'puppeteer-core'
import { Builder } from 'selenium-webdriver'
import firefox from 'selenium-webdriver/firefox.js'
import { fileURLToPath } from 'node:url'
import { execFileSync } from 'node:child_process'
import { mkdtempSync } from 'node:fs'
import { tmpdir } from 'node:os'

const dir = fileURLToPath(new URL('../prf', import.meta.url))
const RP_IDS = ['', 'example.com', 'plaintext.invalid', 'plaintext:unlock']
const which = process.argv[2]

if (which === 'chrome') {
  const browser = await puppeteer.launch({ executablePath: process.env.CHROME_PATH, headless: !process.env.HEADFUL, enableExtensions: true, pipe: true })
  await browser.installExtension(dir)
  const page = await (await browser.waitForTarget((t) => t.url().endsWith('/prf.html'), { timeout: 15000 })).asPage()
  const cdp = await page.createCDPSession()
  await cdp.send('WebAuthn.enable')
  // A security key: CTAP 2.1 over USB with hmac-secret, which Chrome uses for PRF.
  // A fresh one per RP ID, since a refused verification leaves it unusable.
  let id
  console.log('[chrome]', await browser.version())
  for (const rp of RP_IDS) {
    ;({ authenticatorId: id } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: {
      protocol: 'ctap2', ctap2Version: 'ctap2_1', transport: 'usb', hasResidentKey: true,
      hasUserVerification: true, isUserVerified: true, hasHmacSecret: true, automaticPresenceSimulation: true,
    } }))
    const r = await page.evaluate((rp) => withPin(rp), rp)
    await cdp.send('WebAuthn.setUserVerified', { authenticatorId: id, isUserVerified: false })
    console.log(JSON.stringify(await page.evaluate((r) => withoutPin(r), r), null, 1))
    await cdp.send('WebAuthn.removeVirtualAuthenticator', { authenticatorId: id })
  }
  await browser.close()
} else if (which === 'firefox') {
  const UUID = 'c3a1e7d2-5b4f-4e6a-8c9d-1f2e3d4c5b6a'
  const opts = new firefox.Options()
  opts.setBinary(process.env.FIREFOX_PATH)
  if (!process.env.HEADFUL) opts.addArguments('-headless')
  opts.setPreference('extensions.webextensions.uuids', JSON.stringify({ 'prf-spike@getplaintext.org': UUID }))
  // WebDriver's virtual authenticators answer only through the soft token.
  opts.setPreference('security.webauth.webauthn_enable_softtoken', true)
  opts.setPreference('security.webauth.webauthn_enable_usbtoken', false)
  const d = await new Builder().forBrowser('firefox').setFirefoxOptions(opts).setFirefoxService(new firefox.ServiceBuilder().addArguments('--allow-system-access')).build()
  // Firefox installs a directory as a temporary add-on only from a zip.
  const xpi = `${mkdtempSync(`${tmpdir()}/prf-`)}/prf.xpi`
  execFileSync('zip', ['-qj', xpi, ...['manifest.json', 'background.js', 'prf.html', 'prf.js'].map((f) => `${dir}/${f}`)])
  await d.installAddon(xpi, true)
  await d.wait(async () => {
    for (const h of await d.getAllWindowHandles()) {
      await d.switchTo().window(h)
      if ((await d.getCurrentUrl()).endsWith('/prf.html')) return true
    }
    return false
  }, 15000)
  const caps = await d.getCapabilities()
  console.log('[firefox]', caps.get('browserVersion'))
  const { VirtualAuthenticatorOptions } = await import('selenium-webdriver/lib/virtual_authenticator.js')
  const o = new VirtualAuthenticatorOptions()
  o.setProtocol('ctap2_1')
  o.setTransport('usb')
  o.setHasUserVerification(true)
  const js = (src, arg) => d.executeAsyncScript(`const done = arguments[1]; (${src})(arguments[0]).then(done, (e) => done({ error: String(e) }))`, arg)
  for (const rp of [...RP_IDS, UUID]) {
    o.setIsUserVerified(true)
    await d.addVirtualAuthenticator(o)
    const r = await js('withPin', rp)
    await d.setUserVerified(false)
    console.log(JSON.stringify(await js('withoutPin', r), null, 1))
    await d.removeVirtualAuthenticator()
  }
  await d.quit()
}

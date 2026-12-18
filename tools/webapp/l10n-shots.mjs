// Screenshots of the web app in other languages (board #1668), for checking long German/Russian strings and
// Arabic's right-to-left layout by eye: node tools/webapp/l10n-shots.mjs URL OUTDIR LANG... (a fresh server each run).
import { chromium } from 'playwright-core'
import { mkdirSync } from 'node:fs'
const [url, out, ...langs] = process.argv.slice(2)
const browser = await chromium.launch({ channel: 'chrome' })
for (const lang of langs) {
  for (const [w, h, tag] of [[390, 844, 'phone'], [1280, 800, 'desktop']]) {
    const dir = `${out}/${lang}`
    mkdirSync(dir, { recursive: true })
    const ctx = await browser.newContext({ locale: lang, viewport: { width: w, height: h } })
    const page = await ctx.newPage()
    page.on('pageerror', (e) => console.log(`[${lang}] page error: ${e.message}`))
    await page.goto(`${url}/app/`)
    await page.locator('.step h1').waitFor()
    await page.screenshot({ path: `${dir}/${tag}-1-welcome.png` })
    if (tag === 'phone') {
      await page.locator('.step button.primary').first().click()
      await page.locator('.step button.primary').first().click() // the server: this one
      await page.locator('input[type=password]').first().waitFor()
      await page.locator('input:not([type=password]):not([type=checkbox])').first().fill(`u${lang.replace('-', '').toLowerCase()}`)
      await page.locator('input[type=password]').first().fill('correct-horse-battery-staple-9')
      await page.screenshot({ path: `${dir}/${tag}-2-create.png` })
      await page.locator('.step button.primary').first().click()
      await page.locator('.secret-key').waitFor()
      await page.waitForTimeout(1500)
      await page.screenshot({ path: `${dir}/${tag}-3-kit.png`, fullPage: true })
      await ctx.grantPermissions(['clipboard-read', 'clipboard-write'])
      await page.locator('button:has(svg.icon-copy)').first().click()
      await page.locator('button.primary:not([disabled])').last().click()
      await page.locator('.shell').waitFor()
      await page.waitForTimeout(1500)
      await page.screenshot({ path: `${dir}/${tag}-4-home.png` })
      await page.setViewportSize({ width: 1280, height: 800 })
      await page.locator('button.nav:has(svg.icon-settings)').click()
      await page.waitForTimeout(800)
      await page.screenshot({ path: `${dir}/desktop-5-settings.png`, fullPage: true })
      await page.setViewportSize({ width: 820, height: 1180 })
      await page.waitForTimeout(500)
      await page.screenshot({ path: `${dir}/tablet-5-settings.png` })
    }
    await ctx.close()
  }
}
await browser.close()

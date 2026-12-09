// The stores' 1280×800 screenshots, framed from the real captures extension/test/browsers/chrome.mjs takes:
//   extension/test/browsers/run.sh /tmp/shots
//   CHROME_PATH=... node extension/store/frame.mjs /tmp/shots/chrome
// writes 1-popup.png … 5-save.png next to this file. The published set had the demo site at http://shop.example
// (Chrome sent it to site.mjs through a little proxy) and its settings page signed in to Plaintext Cloud.
import puppeteer from '../test/browsers/node_modules/puppeteer-core/lib/esm/puppeteer/puppeteer-core.js'
import { readFileSync } from 'node:fs'

const raw = process.argv[2]
const here = new URL('.', import.meta.url).pathname
const img = (f) => `data:image/png;base64,${readFileSync(`${raw}/${f}-light.png`).toString('base64')}`
const font = `data:font/woff2;base64,${readFileSync(`${here}/../../docs/fonts/instrument-serif.woff2`).toString('base64')}`

// [file, headline, line under it, the page behind (or none), the extension page in front, its crop height]
const shots = [
  ['1-popup', 'Your logins for this site come first', 'Open Plaintext on a sign-in page and the logins saved for that site sit at the top, ready to fill.', '04-site-filled', '03-popup-site-first', 440],
  ['2-fill', 'Filled only when you ask', 'A login fills when you press Fill or the shortcut, and only on the site it belongs to, never inside frames.', '04-site-filled', '05-popup-item', 480],
  ['3-settings', 'Sign in with your Emergency Kit', 'Add accounts on Plaintext Cloud or your own server, then unlock with your password or a security key.', null, '02-settings-signed-in', 860],
  ['4-generator', 'Strong passwords on the spot', 'The generator makes a new password and puts it straight into the sign-up form you are on.', null, '07-popup-generator', 420],
  ['5-save', 'New logins saved as you go', 'After you sign up somewhere, the popup offers to save the login. The offer never appears inside the page.', '08-site-after-signup', '09-popup-save-offer', 510],
]

const browser = await puppeteer.launch({ executablePath: process.env.CHROME_PATH, headless: true })
const page = await browser.newPage()
await page.setViewport({ width: 1280, height: 800 })
for (const [name, title, line, behind, front, height] of shots) {
  const [width, rawWidth] = front.includes('settings') ? [600, 800] : [360, 360]
  const shown = (height * width) / rawWidth // the capture's top `height` pixels, scaled to `width`
  await page.setContent(`<!doctype html><style>
    @font-face { font-family: Serif; src: url(${font}); }
    body { margin: 0; width: 1280px; height: 800px; background: #f3f2ec; font-family: -apple-system, system-ui, sans-serif; display: flex; align-items: center; overflow: hidden; }
    .copy { width: 430px; margin-left: 80px; }
    h1 { font-family: Serif; font-weight: 400; font-size: 54px; line-height: 1.05; color: #141413; margin: 0 0 20px; }
    p { font-size: 21px; line-height: 1.45; color: #3a3a35; margin: 0; }
    .stage { position: relative; flex: 1; height: 100%; }
    .page { position: absolute; left: 30px; top: 110px; width: 640px; border-radius: 12px; box-shadow: 0 10px 40px #0002; background: #fff; overflow: hidden; }
    .page img { width: 100%; display: block; }
    .ext { position: absolute; right: 60px; top: ${behind ? 70 : (800 - shown) / 2}px; width: ${width}px; height: ${shown}px;
      border-radius: 12px; box-shadow: 0 16px 50px #0003; overflow: hidden; background: #fbfbf8; }
    .ext img { width: 100%; display: block; }
  </style><div class="copy"><h1>${title}</h1><p>${line}</p></div><div class="stage">
    ${behind ? `<div class="page"><img src="${img(behind)}"></div>` : ''}<div class="ext"><img src="${img(front)}"></div></div>`)
  await page.evaluate(() => document.fonts.ready)
  await page.screenshot({ path: `${here}/${name}.png` })
  console.log(`${here}${name}.png`)
}
await browser.close()

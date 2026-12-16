// The feedback email under Node: `node --test extension/test`. The same text as core/src/feedback.rs's test.
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { browserName, CLOUD, feedbackMail } from '../lib/ui.js'

test('the same email as the apps write', () => {
  const f = feedbackMail({ platform: 'iPhone', version: '0.1.9', build: '286', os: 'iOS 26.1', device: 'iPhone17,1', language: 'en-US', servers: ['https://vault.getplaintext.org'] })
  assert.equal(f.subject, 'Plaintext feedback (iPhone 0.1.9)')
  assert.equal(f.body, '\n\n--\nApp: Plaintext iPhone 0.1.9 (286)\nSystem: iOS 26.1\nDevice: iPhone17,1\nLanguage: en-US\nServer: Plaintext Cloud\n')
  assert.equal(
    f.url,
    'mailto:support@borodutch.com?subject=Plaintext%20feedback%20%28iPhone%200.1.9%29&body=%0D%0A%0D%0A--%0D%0AApp%3A%20Plaintext%20iPhone%200.1.9%20%28286%29%0D%0ASystem%3A%20iOS%2026.1%0D%0ADevice%3A%20iPhone17%2C1%0D%0ALanguage%3A%20en-US%0D%0AServer%3A%20Plaintext%20Cloud%0D%0A',
  )
  assert.equal(f.text, 'To: support@borodutch.com\nSubject: Plaintext feedback (iPhone 0.1.9)\n\nApp: Plaintext iPhone 0.1.9 (286)\nSystem: iOS 26.1\nDevice: iPhone17,1\nLanguage: en-US\nServer: Plaintext Cloud\n')
  const own = { platform: 'Linux', version: '0.1.9', os: 'Arch Linux', servers: ['https://vault.family.example:8443'] }
  assert.equal(feedbackMail(own).body, '\n\n--\nApp: Plaintext Linux 0.1.9\nSystem: Arch Linux\nServer: self-hosted\n')
  assert.ok(!feedbackMail(own).url.includes('family'))
  assert.ok(feedbackMail({ ...own, servers: ['https://VAULT.getplaintext.org/', 'http://10.0.0.2:8080'] }).body.endsWith('Server: Plaintext Cloud and self-hosted\n'))
  assert.ok(!feedbackMail({ ...own, servers: [] }).body.includes('Server'))
  // An account row with no server (a paired app's) neither throws nor counts.
  assert.ok(feedbackMail({ ...own, servers: [undefined, CLOUD] }).body.endsWith('Server: Plaintext Cloud\n'))
  const web = feedbackMail({ platform: 'Web', os: 'Firefox 133 on Linux', language: 'fr' })
  assert.equal(web.subject, 'Plaintext feedback (Web)')
  assert.equal(web.url, 'mailto:support@borodutch.com?subject=Plaintext%20feedback%20%28Web%29&body=%0D%0A%0D%0A--%0D%0AApp%3A%20Plaintext%20Web%0D%0ASystem%3A%20Firefox%20133%20on%20Linux%0D%0ALanguage%3A%20fr%0D%0A')
})

test('Plaintext Cloud is the same address as in Rust', () => {
  const rust = readFileSync(new URL('../../core/src/feedback.rs', import.meta.url), 'utf8')
  assert.equal(rust.match(/pub const CLOUD: &str = "([^"]+)"/)[1], CLOUD)
})

test('browsers by name', () => {
  assert.equal(browserName('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36'), 'Chrome 131 on macOS')
  assert.equal(browserName('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0'), 'Edge 131 on Windows')
  assert.equal(browserName('Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0'), 'Firefox 133 on Linux')
  assert.equal(browserName('Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1'), 'Safari 18 on iOS')
  assert.equal(browserName('Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36'), 'Chrome 131 on Android')
})

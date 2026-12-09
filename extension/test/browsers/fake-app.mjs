// A stand-in for the Plaintext app's extension handler (apple/Safari/SafariWebExtensionHandler.swift),
// as a native-messaging host: it answers the messages safari.js sends, for two logins on
// localhost:8090, and appends each question's action and page to $FAKE_APP_LOG.
import { appendFileSync } from 'node:fs'
import { codes, totpSecret } from './totp.mjs'

const ACCOUNT = 'alice-account'
const ITEMS = [
  { id: 'demo', title: 'Demo shop', username: 'alice@example.com', password: 'hunter2-demo', totp: totpSecret },
  { id: 'second', title: 'Second shop', username: 'second@example.com', password: 'second-demo', totp: '' },
]
const here = (page) => /^http:\/\/localhost:8090\//.test(page ?? '')

function answer(m) {
  const it = ITEMS.find((i) => i.id === m.id)
  switch (m.action) {
    case 'status':
      return { native: true, unlock: 'Unlock with Touch ID', accounts: [{ key: ACCOUNT, server: 'https://plaintext.example', username: 'alice', unlocked: true }] }
    case 'list':
      return {
        several: false,
        rows: ITEMS.map((i) => ({ account: ACCOUNT, account_name: 'alice', vault: 'v', id: i.id, vault_name: 'Private', kind: 'login', title: i.title, username: i.username, favorite: false, here: here(m.page), has_password: true, has_totp: Boolean(i.totp), writable: false })),
      }
    case 'fill':
      if (!it) throw { name: 'not_found', message: 'that item' }
      if (!here(m.page)) throw { name: 'refused', message: `${it.title} isn't saved for this site` }
      return { username: it.username, password: it.password }
    case 'item':
      return { title: it.title, kind: 'login', username: it.username, password: it.password, totp: it.totp, urls: ['http://localhost:8090'], notes: '', sections: [] }
    case 'totp':
      return [codes()[0], 30 - (Math.floor(Date.now() / 1000) % 30)]
    case 'copied':
      return { count: 0, seconds: 90 }
    case 'open':
      return true
  }
  throw { name: 'refused', message: 'Do this in the Plaintext app.' }
}

// One message per connection (sendNativeMessage): a 4-byte length, then JSON, each way.
let buf = Buffer.alloc(0)
process.stdin.on('data', (chunk) => {
  buf = Buffer.concat([buf, chunk])
  if (buf.length < 4 || buf.length < 4 + buf.readUInt32LE(0)) return
  const m = JSON.parse(buf.subarray(4, 4 + buf.readUInt32LE(0)))
  appendFileSync(process.env.FAKE_APP_LOG, `${JSON.stringify({ action: m.action, page: m.page })}\n`)
  let r
  try {
    r = { ok: answer(m) ?? null }
  } catch (e) {
    r = { error: { name: e.name ?? 'refused', message: e.message ?? String(e) } }
  }
  const out = Buffer.from(JSON.stringify(r))
  const len = Buffer.alloc(4)
  len.writeUInt32LE(out.length)
  process.stdout.write(Buffer.concat([len, out]), () => process.exit(0))
})

// A stand-in for the Plaintext app's extension handler (apple/Safari/SafariWebExtensionHandler.swift),
// as a native-messaging host: it answers the messages safari.js sends, for two logins on
// localhost:8090, a card and an identity, and appends each question's action, page, username and copied text to
// $FAKE_APP_LOG. With the file $FAKE_APP_OLD present it's an app from before the native copy (and before New login
// and Words); with $FAKE_APP_LOCKED present it's locked, until an `unlock` (Touch ID, say yes) takes the file away.
// With $FAKE_APP_MANY present it has nine logins for the site; with $FAKE_APP_KEYS, two passkeys in the first and an
// app that signs in with them (its answer to `no` in that file is a no, and `old` is one from before passkeys in frames).
// Its signing-in settings (Safari's, in the Mac app) are the JSON in $FAKE_APP_AUTOFILL, else both on.
import { appendFileSync, existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { codes, totpSecret } from './totp.mjs'
const ABSENT = Symbol('no answer')

const ACCOUNT = 'alice-account'
const ITEMS = [
  { id: 'demo', title: 'Demo shop', username: 'alice@example.com', password: 'hunter2-demo', totp: totpSecret, sections: [{ title: 'Bank', fields: [['Second code', 'otp', totpSecret], ['Broken code', 'otp', 'not base32!']] }] },
  { id: 'second', title: 'Second shop', username: 'second@example.com', password: 'second-demo', totp: '' },
  // As wasm/tests/extension.rs seeds them for chrome.mjs, a PIN included.
  { id: 'visa', kind: 'card', title: 'Demo Visa', subtitle: 'Visa •••• 1111', sections: [{ title: '', fields: [['Cardholder name', 'text', 'Alice Example'], ['Number', 'card_number', '4111 1111 1111 1111'], ['Verification number', 'concealed', '123'], ['Expiry date', 'month_year', '2029-07'], ['PIN', 'concealed', '9876']] }, { title: 'Billing address', fields: [['Street address', 'text', '1 Main St'], ['Apartment', 'text', 'Apt 4'], ['City', 'text', 'Springfield'], ['State', 'text', 'IL'], ['Postal code', 'text', '62701'], ['Country', 'text', 'Germany']] }] },
  { id: 'home', kind: 'identity', title: 'Alice at home', sections: [{ title: '', fields: [['First name', 'text', 'Alice'], ['Last name', 'text', 'Example'], ['Email', 'email', 'alice@example.com'], ['Phone', 'phone', '+1 555 0100'], ['Address', 'address', '1 Main St'], ['City', 'text', 'Springfield'], ['Postal code', 'text', '62701'], ['Country', 'text', 'Germany']] }] },
].map((i) => ({ kind: 'login', username: '', password: '', totp: '', ...i, sections: (i.sections ?? []).map((s) => ({ title: s.title, fields: s.fields.map(([label, type, value]) => ({ label, type, value })) })) }))
// With $FAKE_APP_MANY, more logins for the site than the account picker shows at once, and a second card, with no code,
// apartment or country, and a state the pages' menus don't have.
if (existsSync(process.env.FAKE_APP_MANY ?? '')) ITEMS.push({ ...ITEMS[2], id: 'work', title: 'Work card', subtitle: 'Mastercard •••• 4444', sections: [[['Cardholder name', 'text', 'Bob Example'], ['Number', 'card_number', '5555 5555 5555 4444'], ['Expiry date', 'month_year', '2030-09']], [['Street address', 'text', '2 Work Rd'], ['City', 'text', 'Shelbyville'], ['State', 'text', 'IN'], ['Postal code', 'text', '46176']]].map((fields) => ({ title: '', fields: fields.map(([label, type, value]) => ({ label, type, value })) })) })
if (existsSync(process.env.FAKE_APP_MANY ?? '')) for (let n = 3; n < 10; n++) ITEMS.push({ ...ITEMS[1], id: `shop-${n}`, title: `Shop ${n}`, username: `user${n}@example.com` })
const here = (page) => /^(http:\/\/localhost:8090|https:\/\/www\.plex\.tv|https:\/\/plex\.example)\//.test(page ?? '')
// With $FAKE_APP_WAYS, a login of the other site's, which signs in with Google.
if (existsSync(process.env.FAKE_APP_WAYS ?? '')) ITEMS.push({ ...ITEMS[1], id: 'other', title: 'Other site', username: 'alice@example.com', password: '', sign_in: 'Google' })
const hereFor = (i, page) => (i.id === 'other' ? /^http:\/\/127\.0\.0\.1:8091\//.test(page ?? '') : here(page))
const withKeys = () => existsSync(process.env.FAKE_APP_KEYS ?? '')
const b64 = (x) => Buffer.from(x).toString('base64url')
// With $FAKE_APP_ONE, only the first login for the site.
if (existsSync(process.env.FAKE_APP_ONE ?? '')) ITEMS.splice(1, 1)
const KEYS = ['alice@example.com', 'alice-at-work'].map((user, n) => ({ credential: b64(`demo-key-${n}`), user, rp: 'localhost' }))
const locked = () => existsSync(process.env.FAKE_APP_LOCKED ?? '')

function answer(m) {
  const it = ITEMS.find((i) => i.id === m.id)
  if (locked() && ['list', 'fill', 'item', 'saveOffer', 'saveLogin', 'vaults', 'addLogin'].includes(m.action)) throw { name: 'locked', message: 'Unlock Plaintext first.' }
  switch (m.action) {
    case 'unlock':
      rmSync(process.env.FAKE_APP_LOCKED ?? '', { force: true })
      return [{ key: ACCOUNT, ok: true }]
    case 'autofill': {
      // `fail` in the file: the app can't say; `absent`: a reply with no answer in it.
      const saved = existsSync(process.env.FAKE_APP_AUTOFILL ?? '') ? readFileSync(process.env.FAKE_APP_AUTOFILL, 'utf8') : null
      if (saved === 'fail') throw { name: 'refused', message: 'no settings' }
      if (saved === 'absent') return ABSENT
      return saved ? JSON.parse(saved) : { auto: true, picker: true, v: 2 }
    }
    // "Never show the list on this site": kept with the settings.
    case 'neverHere': {
      const was = JSON.parse(readFileSync(process.env.FAKE_APP_AUTOFILL, 'utf8'))
      writeFileSync(process.env.FAKE_APP_AUTOFILL, JSON.stringify({ ...was, never: [...(was.never ?? []), m.site] }))
      return true
    }
    case 'status':
      return { native: true, unlock: 'Unlock with Touch ID', accounts: [{ key: ACCOUNT, server: 'https://plaintext.example', username: 'alice', unlocked: !locked() }], ...(withKeys() && { passkeys: true, ...(readFileSync(process.env.FAKE_APP_KEYS, 'utf8') !== 'old' && { passkeyFrames: true }) }), ...(existsSync(process.env.FAKE_APP_OLD) ? {} : { newLogin: true, words: true, usernames: true }) }
    case 'list':
      return {
        several: false,
        rows: ITEMS.map((i) => ({ account: ACCOUNT, account_name: 'alice', vault: 'v', id: i.id, vault_name: 'Private', kind: i.kind, title: i.title, username: i.username || i.subtitle || '', favorite: false, here: i.kind === 'login' && hereFor(i, m.page), has_password: Boolean(i.password), has_totp: Boolean(i.totp), sign_in: i.sign_in ?? '', writable: false, ...(withKeys() && i.id === 'demo' && here(m.page) && { passkeys: KEYS }) })),
      }
    case 'fill':
      if (!it || it.kind !== 'login') throw { name: 'not_found', message: 'that item' }
      if (!here(m.page)) throw { name: 'refused', message: `${it.title} isn't saved for this site` }
      return { username: it.username, password: it.password }
    case 'passkeyGet': {
      if (!withKeys()) throw { name: 'none', message: 'No passkey here.' }
      if (readFileSync(process.env.FAKE_APP_KEYS, 'utf8') === 'no') throw { name: 'not_allowed', message: 'No.' }
      const id = m.pick?.credential ?? KEYS[0].credential
      return { credentialId: id, clientDataJSON: b64('{}'), authenticatorData: b64('data'), signature: b64('signature'), userHandle: b64(KEYS.find((k) => k.credential === id).user) }
    }
    case 'item':
      if (!it) throw { name: 'not_found', message: 'that item' }
      return { title: it.title, kind: it.kind, username: it.username, password: it.password, totp: it.totp, urls: it.kind === 'login' ? ['http://localhost:8090'] : [], notes: '', conceal_notes: false, sections: it.sections }
    case 'totp':
      if (m.spec !== totpSecret) return null
      return [codes()[0], 30 - (Math.floor(Date.now() / 1000) % 30)]
    case 'generate':
      if (m.recipe?.type === 'username') return { password: 'correcthorse42', bits: 30 }
      return m.recipe?.type === 'memorable' ? { password: 'Correct-Horse-Battery-Staple', bits: 51 } : { password: 'Generated-pw-1234567890!', bits: 120 }
    // The app keeps the history of what was generated and used, and has the Identity items' addresses.
    case 'generated':
      if (existsSync(process.env.FAKE_APP_OLD)) break
      return true
    case 'ownNames':
      if (existsSync(process.env.FAKE_APP_OLD)) break
      return [{ value: 'alice@example.com', title: 'Alice at home' }]
    case 'copied':
      return { count: 0, seconds: 90 }
    case 'copy':
      if (existsSync(process.env.FAKE_APP_OLD)) break
      return { count: 7, seconds: 60 }
    case 'open':
      return true
    // A login submitted or generated on a page: a new one when it has a username.
    case 'saveOffer':
      return m.username ? { key: ACCOUNT, offer: 'new', username: m.username } : null
    case 'saveLogin':
      if (m.key !== ACCOUNT || !m.password) throw { name: 'refused', message: 'bad save' }
      return true
    // The popup's New login.
    case 'vaults':
      if (existsSync(process.env.FAKE_APP_OLD)) break
      return [{ key: ACCOUNT, account: 'alice@plaintext.example', id: 'v', name: 'Private', default: true }]
    // A new id each time, as the app makes them.
    case 'newItemId':
      if (existsSync(process.env.FAKE_APP_OLD)) break
      return `new-${process.hrtime.bigint()}`
    case 'addLogin':
      if (existsSync(process.env.FAKE_APP_OLD)) break
      // An id only from `newItemId` (Safari); paired, the app makes it.
      if (m.key !== ACCOUNT || m.vault !== 'v' || (m.id != null && !m.id.startsWith('new-'))) throw { name: 'refused', message: 'bad add' }
      // The Windows app out of storage: it keeps the login, but says no.
      if (m.title === 'Kept shop') throw { name: 'refused', message: 'Your account is out of storage.' }
      // Out of storage (507): Safari's app keeps nothing and says so as a server error.
      if (m.title === 'Full shop') throw { name: 'server', message: 'Your account is out of storage.' }
      // The answer got lost: the app took it back, and Save stays on.
      if (m.title === 'Lost shop') throw { name: 'network', message: 'Can’t reach the server.' }
      return { id: m.id ?? 'added' }
  }
  throw { name: 'refused', message: 'Do this in the Plaintext app.' }
}

// One message per connection (sendNativeMessage): a 4-byte length, then JSON, each way.
let buf = Buffer.alloc(0)
process.stdin.on('data', (chunk) => {
  buf = Buffer.concat([buf, chunk])
  if (buf.length < 4 || buf.length < 4 + buf.readUInt32LE(0)) return
  const m = JSON.parse(buf.subarray(4, 4 + buf.readUInt32LE(0)))
  appendFileSync(process.env.FAKE_APP_LOG, `${JSON.stringify({ action: m.action, page: m.page, username: m.username, text: m.text, title: m.title, quiet: m.quiet, ...(m.action === 'addLogin' && { id: m.id, password: m.password, url: m.url, notes: m.notes, exact: m.exact }), type: m.recipe?.type, ...(m.action === 'passkeyGet' && { top: m.top, pick: m.pick, active: m.active, launch: m.launch }), ...(m.action === 'generated' && { value: m.value }) })}\n`)
  let r
  try {
    const a = answer(m)
    r = a === ABSENT ? {} : { ok: a ?? null }
  } catch (e) {
    r = { error: { name: e.name ?? 'refused', message: e.message ?? String(e) } }
  }
  const out = Buffer.from(JSON.stringify(r))
  const len = Buffer.alloc(4)
  len.writeUInt32LE(out.length)
  process.stdout.write(Buffer.concat([len, out]), () => process.exit(0))
})

// lib/auto.js's choice of the login that signs in by itself, and tabs.js's per-site key, under Node.
import test from 'node:test'
import assert from 'node:assert/strict'

const { choose, defaults } = await import('../lib/auto.js')
const { siteOf } = await import('../lib/tabs.js')

const row = (id, username) => ({ account: 'a', vault: 'v', id, username })
const alice = row('1', 'alice@gmail.com')
const bob = row('2', 'bob@gmail.com')
const carol = row('3', 'Carol@Gmail.com')
const ids = (r) => r && { key: r.account, vault: r.vault, id: r.id }

test('the page names the account (the email Google shows on its password and code steps)', () => {
  assert.equal(choose([alice, bob, carol], { emails: ['support@google.com', 'carol@gmail.com'] }, null, null), carol)
  // Named beats the step before and the last used.
  assert.equal(choose([alice, bob], { emails: ['bob@gmail.com'] }, ids(alice), ids(alice)), bob)
})

test('then the step before, the only login, the last used; otherwise nothing (the picker asks)', () => {
  assert.equal(choose([alice, bob], {}, ids(bob), ids(alice)), bob)
  assert.equal(choose([alice], {}, null, null), alice)
  assert.equal(choose([alice, bob], {}, null, ids(bob)), bob)
  assert.equal(choose([alice, bob], {}, null, null), null)
  assert.equal(choose([], {}, null, ids(bob)), null)
})

test('a username already typed that no login has: nothing', () => {
  assert.equal(choose([alice], { typed: 'mallory@gmail.com' }, null, null), null)
  assert.equal(choose([alice, bob], { typed: 'BOB@gmail.com' }, null, ids(alice)), bob)
})

test('a code step: the named login without a code is nothing, never another login\'s code', () => {
  const code = (r) => r.has_totp
  const bobCode = { ...bob, has_totp: true }
  assert.equal(choose([alice, bobCode], { emails: ['alice@gmail.com'] }, null, null, code), null)
  assert.equal(choose([alice, bobCode], {}, ids(alice), null, code), null)
  assert.equal(choose([alice, bobCode], { emails: ['bob@gmail.com'] }, null, null, code), bobCode)
})

test('a page that names an account by itself (a step with no field for it): no login with that email, nothing', () => {
  assert.equal(choose([alice], { emails: ['mallory@gmail.com'], alone: true }, null, null), null)
  // Not every login is an email: the email may be another thing on the page.
  assert.equal(choose([alice, row('4', 'dave')], { emails: ['mallory@gmail.com'], alone: true }, null, ids(alice)), alice)
})

test('the per-site key', () => {
  assert.equal(siteOf('accounts.google.com'), 'google.com')
  assert.equal(siteOf('www.example.co.uk'), 'example.co.uk')
  assert.equal(siteOf('localhost:8090'), 'localhost')
  assert.equal(siteOf('127.0.0.1:8091'), '127.0.0.1')
})

test('the settings: both on by default; an "off" saved before that (no v) counts as on, one saved since stays', () => {
  assert.deepEqual(defaults(), { picker: true, auto: true })
  assert.deepEqual(defaults({ auto: false, picker: true }), { picker: true, auto: true })
  assert.deepEqual(defaults({ auto: false, picker: false }), { picker: false, auto: false })
  assert.deepEqual(defaults({ auto: false, picker: false, v: 2 }), { picker: false, auto: false, v: 2 })
  assert.deepEqual(defaults({ auto: true, picker: true, v: 2 }), { picker: true, auto: true, v: 2 })
})

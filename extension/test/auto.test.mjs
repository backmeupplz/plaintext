// lib/auto.js's choice of the login that signs in by itself, and tabs.js's per-site key, under Node.
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

// lib/auto.js's own storage and tabs: tab 2 is in a private window.
const stored = {}
const urls = {} // the tabs' pages now
const session = {}
const told = [] // what the tabs' pages are told to do
globalThis.chrome = {
  storage: { session: { get: async (k) => ({ [k]: session[k] }), remove: async (k) => void delete session[k], set: async (x) => void Object.assign(session, structuredClone(x)) }, local: { get: async (k) => ({ [k]: stored[k] }), set: async (x) => void Object.assign(stored, structuredClone(x)) }, onChanged: { addListener() {} } },
  // (Tab 4 was opened by tab 3.)
  tabs: { get: async (id) => ({ id, incognito: id === 2, openerTabId: id === 4 ? 3 : undefined, url: urls[id] ?? 'https://example.com/login' }), sendMessage: async (id, msg) => (msg.action === 'hints' ? (id === 40 ? { kind: 'password', ways: ['Google'] } : undefined) : void told.push([id, msg.op, msg.way].filter(Boolean).join(' '))) },
}
const { choose, defaults, fromLoginPage, fromPicker, lastUsed, onBox, onCard, onStep, setUsed, signInFromPopup } = await import('../lib/auto.js')
const { cardPage, loginPage, siteOf, takesLogin } = await import('../lib/tabs.js')

const row = (id, username) => ({ account: 'a', vault: 'v', id, username })
const alice = row('1', 'alice@gmail.com')
const bob = row('2', 'bob@gmail.com')
const carol = row('3', 'Carol@Gmail.com')
const ids = (r) => r && { key: r.account, vault: r.vault, id: r.id }

test("a login goes into a frame of the page's own origin, or Apple's sign-in in Apple's pages, and no other", () => {
  const apple = 'https://idmsa.apple.com/appleauth/auth/authorize/signin?frame_id=x'
  for (const page of ['https://appstoreconnect.apple.com/login', 'https://apple.com/', 'https://www.icloud.com/']) assert.ok(takesLogin(page, apple), page)
  for (const page of ['http://appstoreconnect.apple.com/', 'https://apple.com.evil.example/', 'https://notapple.com/', 'https://example.com/']) assert.ok(!takesLogin(page, apple), page)
  for (const url of ['http://idmsa.apple.com/', 'https://idmsa.apple.com:8443/', 'https://x.idmsa.apple.com/', 'https://ads.apple.com/', 'https://idmsa.apple.com.evil.example/', 'https://idmsa.apple.com@evil.example/']) assert.ok(!takesLogin('https://appstoreconnect.apple.com/login', url), url)
  assert.ok(takesLogin('https://example.com/a', 'https://example.com/b'))
  assert.ok(!takesLogin('https://example.com/', 'https://login.example.com/'))
  // The other companies' own, each only in its own secure pages.
  for (const [page, url] of [['https://www.plex.tv/sign-in/', 'https://app.plex.tv/auth-form/'], ['https://client.schwab.com/', 'https://sws-gateway-nr.schwab.com/ui/host/'], ['https://mail.163.com/', 'https://dl.reg.163.com/webzj/x']]) {
    assert.ok(takesLogin(page, url), page)
    for (const other of [page.replace('https:', 'http:'), 'https://evil.example/', `https://${new URL(page).host}.evil.example/`, 'https://www.apple.com/']) assert.ok(!takesLogin(other, url), other)
  }
  assert.ok(!takesLogin('https://notplex.tv/', 'https://app.plex.tv/') && !takesLogin('https://www.plex.tv/', 'https://ads.plex.tv/'))
})

test("a content script speaks for its tab's page from the top frame, a frame of its origin or Apple's sign-in frame, and from no other", () => {
  const top = 'https://appstoreconnect.apple.com/login'
  const apple = 'https://idmsa.apple.com/appleauth/auth/signin?widgetKey=x'
  const from = (tab, frameId, url, origin = new URL(url).origin) => loginPage({ tab: { id: 1, url: tab }, frameId, url, origin })
  assert.equal(from(top, 0, top), top)
  assert.equal(from(top, 7, apple), top)
  assert.equal(from('https://evil.example/', 7, apple), null)
  assert.equal(from('http://appstoreconnect.apple.com/', 7, apple), null)
  assert.equal(from(top, 7, 'https://ads.example/'), null)
  const inner = 'https://appstoreconnect.apple.com/inner'
  assert.equal(from(top, 7, inner), top, "a frame of the page's own origin")
  assert.equal(from('http://localhost:8090/a', 7, 'http://localhost:8090/b'), 'http://localhost:8090/a')
  assert.equal(from(top, 7, inner, 'null'), null, 'sandboxed')
  for (const url of ['http://appstoreconnect.apple.com/', 'https://appstoreconnect.apple.com:8443/', 'https://x.appstoreconnect.apple.com/']) assert.equal(from(top, 7, url), null, url)
  assert.equal(from(top, 7, apple, 'null'), null, 'sandboxed')
  assert.equal(from(top, 0, top, 'null'), null, 'sandboxed')
  assert.equal(loginPage({ url: top, frameId: 0 }), null, 'no tab')
})

test("a card's field may be in a payment provider's own frame, in a secure page, and in no other site's", () => {
  const shop = 'https://shop.example/checkout'
  const stripe = 'https://js.stripe.com/v3/elements-inner-card.html#x'
  const from = (tab, frameId, url, origin = new URL(url).origin) => cardPage({ tab: { id: 1, url: tab }, frameId, url, origin })
  for (const url of [stripe, 'https://checkout.pci.shopifyinc.com/build/1/number-ltr.html', 'https://checkoutshopper-live-us.adyen.com/x']) assert.equal(from(shop, 7, url), shop, url)
  assert.equal(from('http://localhost:8090/pay', 7, stripe), 'http://localhost:8090/pay')
  assert.equal(from('http://shop.example/checkout', 7, stripe), null, 'a page anyone on the way can change')
  assert.equal(from(shop, 0, stripe), null, 'not a frame')
  assert.equal(from(shop, 7, stripe, 'null'), null, 'sandboxed')
  for (const url of ['http://js.stripe.com/', 'https://js.stripe.com:8443/', 'https://x.js.stripe.com/', 'https://js.stripe.com.evil.example/', 'https://js.stripe.com@evil.example/', 'https://checkoutshopper-live-evil.adyen.com/', 'https://ads.example/', shop]) assert.equal(from(shop, 7, url), null, url)
  assert.equal(from(undefined, 7, stripe), null)
})

test("a provider's frame may be within a frame of the page's own origin, or Proton's own form, and no other's", () => {
  const { around } = plaintextFields
  assert.ok(around('https://account.proton.me/u/7/mail/subscription', 'https://account-api.proton.me'))
  assert.ok(around('https://mail.proton.me/u/0/inbox', 'https://mail-api.proton.me'))
  assert.ok(around('https://shop.example/checkout', 'https://shop.example'))
  for (const [page, origin] of [
    ['https://account.proton.me/', 'https://mail-api.proton.me'],
    ['https://account.proton.me/', 'https://evil.proton.me'],
    ['https://account.proton.me/', 'http://account-api.proton.me'],
    ['https://account.proton.me/', 'https://account-api.proton.me:8443'],
    ['https://account.proton.me/', 'https://account-api.proton.me.evil.example'],
    ['http://account.proton.me/', 'https://account-api.proton.me'],
    ['https://account.proton.me:8443/', 'https://account-api.proton.me'],
    ['https://account.proton.me.evil.example/', 'https://account-api.proton.me'],
    ['https://evil.example/', 'https://account-api.proton.me'],
    ['https://a.shop.example/', 'https://b.shop.example'],
    ['https://a.shop.example/', 'https://a-api.shop.example'],
  ])
    assert.ok(!around(page, origin), `${origin} in ${page}`)
})

test('the content script is in just those frames from the start', () => {
  const [, own, framed] = JSON.parse(readFileSync(new URL('../manifest.json', import.meta.url))).content_scripts
  assert.deepEqual(own.js, ['own-frame.js'])
  assert.deepEqual(framed.matches, [...Object.keys(plaintextFields.LOGINS), ...plaintextFields.PAYS].map((o) => `${o}/*`))
})

test('the page names the account (the email Google shows on its password and code steps)', () => {
  assert.equal(choose([alice, bob, carol], { emails: ['support@google.com', 'carol@gmail.com'] }, null, null), carol)
  // Named beats the step before and the last used.
  assert.equal(choose([alice, bob], { emails: ['bob@gmail.com'] }, ids(alice), ids(alice)), bob)
})

test('then the step before, the only login, the last used (for the shortcut); otherwise nothing', () => {
  assert.equal(choose([alice, bob], {}, ids(bob), ids(alice)), bob)
  assert.equal(choose([alice], {}, null, null), alice)
  assert.equal(choose([alice, bob], {}, null, ids(bob)), bob)
  assert.equal(choose([alice, bob], {}, null, null), null)
  assert.equal(choose([], {}, null, ids(bob)), null)
})

test('a page that can take a saved passkey: the list, rather than the password by itself (#1965)', async () => {
  const page = 'https://example.com/login'
  const filled = []
  const key = { credential: 'k', user: 'alice', rp: 'example.com' }
  const ops = (waits, here = true) => ({
    list: async () => ({ rows: [{ ...alice, here: true, kind: 'login', has_password: true, passkeys: [key] }] }),
    fill: async (tab, _, __, id) => void filled.push(id),
    passkeys: { here: async () => here, waiting: async () => waits },
  })
  const step = (tab, o, more = {}) => onStep(o, tab, page, { kind: 'password', submit: true, ...more })
  // One the page waits for, by its site; or the page has a passkey button.
  assert.ok((await step(5, ops({ rpId: '', allow: [] })))?.nonce)
  assert.ok((await step(5, ops({ rpId: 'example.com', allow: [] })))?.nonce)
  assert.ok((await step(5, ops(null), { passkey: true }))?.nonce)
  assert.deepEqual(filled, [])
  // None here it takes, or pages' passkeys don't come to Plaintext: the password.
  for (const [tab, o] of [[6, ops({ rpId: 'other.example', allow: [] })], [8, ops(null)], [9, ops(null, false)]]) assert.equal(await step(tab, o, { passkey: tab === 9 }), null, `tab ${tab}`)
  assert.equal(filled.splice(0).length, 3)
  // What the page says while its step waits for one: its button shows, or the person types, and nothing signs in by itself.
  const says = (tab, msg, o = ops(null)) => fromLoginPage(o, msg, { tab: { id: tab, url: page }, frameId: 0, url: page, origin: new URL(page).origin })
  const later = async (tab, msg) => {
    const r = step(tab, ops(null))
    await new Promise((r) => setTimeout(r, 150))
    await says(tab, msg)
    return r
  }
  assert.ok((await later(21, { action: 'pickerShown', passkey: true }))?.nonce)
  assert.equal(session['picker:21'].passkey, true)
  assert.ok((await later(22, { action: 'pickerTyped', typed: 'bo' }))?.nonce)
  assert.equal(session['picker:22'].mine, 'bo')
  assert.ok((await later(24, { action: 'pickerTyped', typed: '' }))?.nonce, 'a username cleared, or a password typed')
  // Another step, or a card's list, takes its place.
  const first = step(23, ops(null))
  const second = await step(23, ops({ rpId: '', allow: [] }))
  assert.equal(await first, null)
  assert.equal(session['picker:23'].nonce, second.nonce)
  const under = step(25, ops({ rpId: 'other.example', allow: [] }))
  const card = { list: async () => ({ rows: [{ kind: 'card' }] }) }
  const { nonce } = await says(25, { action: 'cardStep', kind: 'card' }, card)
  assert.equal(await under, null)
  assert.equal(session['picker:25'].nonce, nonce)
  // A step in another frame of the tab doesn't.
  const inFrame = onStep(ops({ rpId: '', allow: [] }), 26, page, { kind: 'password', submit: true }, { frame: 7, origin: new URL(page).origin })
  assert.equal(await step(26, ops(null), { kind: 'way' }), null)
  assert.ok((await inFrame)?.nonce)
  assert.deepEqual(filled, [])
})

test('a page that opens, with several logins: the picker asks, whichever was used last or by a sign-in before (#1955)', async () => {
  const page = 'https://accounts.google.com/signin'
  const filled = []
  const ops = (...rows) => ({ list: async () => ({ rows: rows.map((r) => ({ ...r, here: true, kind: 'login', has_password: true, has_totp: true })) }), fill: async (tab, key, vault, id, { remember }) => void (filled.push(id), (session[`filled:${tab}`] = { ...remember, key, vault, id, at: Date.now() })) })
  const both = ops(alice, bob)
  const step = (kind, tab = 3, o = both, more = {}) => onStep(o, tab, page, { kind, submit: true, ...more })
  const flow = (steps, more = {}) => (session['filled:3'] = { ...ids(alice), auto: true, username: alice.username, at: Date.now(), steps, ...more })
  const ago = Date.now() - 3 * 60_000
  await setUsed(3, 'google.com', ids(alice))
  for (const kind of ['username', 'password', 'code']) assert.ok((await step(kind))?.nonce, kind)
  assert.deepEqual(filled, [])
  // One login: signs in by itself. So does the one the page names, and the one chosen on the step before.
  assert.equal(await step('username', 3, ops(alice)), null)
  delete session['filled:3']
  assert.equal(await step('password', 3, both, { emails: ['bob@gmail.com'] }), null)
  flow({ username: ago })
  assert.equal(await step('password'), null)
  assert.equal(await step('code'), null)
  assert.deepEqual(filled.splice(0), ['1', '2', '1', '1'])
  // Minutes after that sign-in, its first page again, there or in a tab opened from it: another account may be meant.
  flow({ username: ago, password: ago, code: ago })
  for (const tab of [3, 4]) assert.ok((await step('username', tab))?.nonce, `tab ${tab}`)
  assert.equal(await step('chooser', 4, both, { emails: ['alice@gmail.com', 'bob@gmail.com'] }), null)
  flow({ password: ago, code: ago })
  assert.ok((await step('username'))?.nonce, 'the username typed by hand the first time')
  // Continue with Google: the account it goes on with, in the chooser or on the first page.
  flow({ way: Date.now() })
  assert.deepEqual(await step('chooser', 4, both, { emails: ['alice@gmail.com', 'bob@gmail.com'] }), { choose: 'alice@gmail.com' })
  flow({ way: Date.now() })
  assert.equal(await step('username', 4), null)
  assert.deepEqual(filled, ['1'])
  for (const k of Object.keys(session)) delete session[k]
})

test('a login that signs in with another account: offered by its button on the page, and by itself only once picked (#1969)', async () => {
  const page = 'https://example.com/login'
  const filled = []
  const notion = { ...alice, title: 'Notion', here: true, kind: 'login', sign_in: 'Google' }
  const ops = (...rows) => ({ list: async () => ({ rows }), fill: async (tab, key, vault, id) => void filled.push(id) })
  const step = (o, more = {}, tab = 40) => onStep(o, tab, page, { kind: 'password', submit: true, ways: ['Google', 'Apple'], ...more })
  const list = (o, nonce, tab = 40) => fromPicker(o, tab, { op: 'rows', nonce })
  const forget = (tab = 40) => {
    for (const k of Object.keys(session)) if (k.endsWith(`:${tab}`)) delete session[k]
    told.length = 0
  }
  // Only where the page has that button: not for another provider's, nor on a code step.
  const only = ops(notion)
  assert.equal(await step(only, { ways: ['GitHub'] }), null)
  assert.equal(await step(only, { kind: 'code' }), null)
  assert.equal(await step(ops({ ...notion, here: false })), null)
  for (const kind of ['way', 'username', 'password']) {
    const { nonce } = await step(only, { kind })
    assert.deepEqual((await list(only, nonce)).rows.map((r) => [r.id, r.way]), [['1', 'Google']], kind)
    assert.deepEqual(told, [], 'nothing pressed by itself')
  }
  // A pick presses it, and Google's pages go on as that account.
  const pick = { op: 'pick', nonce: session['picker:40'].nonce, key: 'a', vault: 'v', id: '1' }
  await assert.rejects(fromPicker(only, 40, pick), { name: 'not_found' }, 'it has no password')
  await fromPicker(only, 40, { ...pick, way: 'Google' })
  assert.deepEqual(told.splice(0), ['40 hide', '40 clickWay Google'])
  assert.equal(session['filled:40'].email, 'alice@gmail.com')
  assert.deepEqual(await lastUsed(40, 'example.com'), { ...ids(alice), way: true })
  // Back on this page right after: it's never pressed again by itself, nor is the login's password filled instead.
  const both = { ...notion, has_password: true }
  for (const o of [only, ops(both)]) assert.ok((await step(o))?.nonce)
  assert.deepEqual([told, filled], [[], []])
  // Next time, by itself; with *Sign in automatically* off, or another login to choose from, it asks.
  forget()
  assert.equal(await step(only, { kind: 'way' }), null)
  assert.deepEqual(told.splice(0), ['40 clickWay Google'])
  forget()
  assert.equal(await step(ops(both)), null)
  assert.deepEqual([told.splice(0), filled], [['40 clickWay Google'], []])
  forget()
  assert.ok((await step(ops(notion, { ...bob, here: true, kind: 'login', has_password: true })))?.nonce)
  const other = { ...bob, here: true, kind: 'login', has_password: true }
  for (const o of [ops(notion, other), ops(notion, { ...other, has_password: false, sign_in: 'GitHub' })]) assert.ok((await step(o, { kind: 'way' }))?.nonce)
  // Nor by the button clicked by hand last time, with two logins that say Google. With one, as the account it names.
  stored.used = { 'example.com': { google: true } }
  stored.google = { 'example.com': { at: 1, email: 'someone@gmail.com' } }
  assert.ok((await step(ops(notion, { ...other, has_password: false, sign_in: 'Google' }), { kind: 'way' }))?.nonce)
  assert.deepEqual(told, [])
  assert.ok((await step(only, { kind: 'way' }))?.nonce, 'it was someone else last time')
  stored.google = { 'example.com': { at: 1, email: 'alice@gmail.com' } }
  assert.equal(await step(only, { kind: 'way' }), null)
  assert.deepEqual([told.splice(0), session['filled:40'].email], [['40 clickWay Google'], 'alice@gmail.com'])
  // Never where the page names someone else, typed there or shown by a step without a username field.
  const others = [{ kind: 'username', typed: 'bob@gmail.com' }, { alone: true, emails: ['bob@gmail.com'] }]
  for (const used of [{ google: true }, { ...ids(alice), way: true }]) {
    for (const more of others) {
      forget()
      stored.used = { 'example.com': used }
      assert.ok((await step(only, more))?.nonce)
      assert.deepEqual(told, [])
    }
    forget()
    assert.equal(await step(only, { alone: true, emails: ['alice@gmail.com'] }), null)
    assert.deepEqual(told.splice(0), ['40 clickWay Google'])
  }
  // Back after the loop guard's two minutes: the same sign-in still, so its password isn't sent instead.
  session['filled:40'].steps.way -= 3 * 60_000
  assert.ok((await step(ops(both)))?.nonce)
  assert.deepEqual([told, filled], [[], []])
  // In a private window, the site isn't noted for what's picked on Google's pages.
  forget(2)
  await fromPicker(only, 2, { ...pick, nonce: (await step(only, {}, 2)).nonce, way: 'Google' })
  assert.deepEqual([told.splice(0), session['idp:2']], [['2 hide', '2 clickWay Google'], undefined])
  forget(2)
  delete stored.google
  forget()
  // Where the page doesn't say it signs in (settings that connect an account, a sign-up), or with it off.
  assert.ok((await step(only, { kind: 'way', submit: false }))?.nonce)
  stored.autofill = { auto: false, picker: true, v: 2 }
  assert.ok((await step(only))?.nonce)
  assert.deepEqual(told, [])
  delete stored.autofill
  // A login the page names is still filled, though another one here has a password and a provider.
  assert.equal(await step(ops(both, other), { emails: [other.username] }), null)
  assert.deepEqual([told, filled.splice(0)], [[], [other.id]])
  // On the provider's pages, never as another account than the login names.
  forget()
  await fromPicker(only, 40, { ...pick, nonce: (await step(only)).nonce, way: 'Google' })
  const google = (r) => onStep(ops({ ...r, here: true, kind: 'login', has_password: true }), 40, 'https://accounts.google.com/', { kind: 'username', submit: true })
  assert.ok((await google({ ...bob, username: 'bob@gmail.com' }))?.nonce)
  assert.deepEqual(filled, [])
  assert.equal(await google({ ...alice, username: 'Alice@gmail.com' }), null)
  assert.deepEqual(filled.splice(0), ['1'])
  // With a password too: asked the first time, each way a row, and then the way it went last.
  forget()
  delete stored.used
  const { nonce } = await step(ops(both))
  assert.deepEqual((await list(ops(both), nonce)).rows.map((r) => r.way), [undefined, 'Google'])
  await setUsed(40, 'example.com', ids(alice))
  assert.equal(await step(ops(both)), null)
  assert.deepEqual([told, filled.splice(0)], [[], ['1']])
  // Remembered here before it was saved: not a second row for the same account, but one for another.
  stored.google = { 'example.com': { at: 1, email: 'alice@gmail.com' } }
  forget()
  const seen = async () => (await list(only, (await step(only)).nonce)).google
  delete stored.used
  assert.equal(await seen(), null)
  stored.google = { 'example.com': { at: 1, email: 'bob@gmail.com' } }
  assert.deepEqual(await seen(), { email: 'bob@gmail.com' })
  delete stored.google
  // Locked, a page with only such buttons asks to unlock only where a login was used.
  const locked = { list: async () => Promise.reject(Object.assign(new Error(), { name: 'locked' })) }
  assert.equal(await step(locked, { kind: 'way' }), null)
  assert.deepEqual(await step(locked), { unlock: true })
  await setUsed(40, 'example.com', { ...ids(alice), way: true })
  assert.deepEqual(await step(locked, { kind: 'way' }), { unlock: true })
  assert.equal(await step(locked, { kind: 'way', submit: false }), null)
  // Another provider's button, and the popup's Sign in, which says when the page has none.
  forget()
  const apple = { ...notion, sign_in: 'Apple' }
  const at = { tabId: 40, key: 'a', vault: 'v', id: '1' }
  session['idp:40'] = { site: 'example.com', at: Date.now() } // Google's button was clicked first
  await fromPicker(ops(apple), 40, { ...pick, way: 'Apple', nonce: (await step(ops(apple, { ...bob, here: true, kind: 'login', has_password: true }))).nonce })
  assert.deepEqual(told.splice(0), ['40 hide', '40 clickWay Apple'])
  assert.equal(session['idp:40'], undefined, 'what comes next is not remembered as the Google login')
  // Two frames of the page's own beside one of another site's.
  const inner = [[0, page], [3, 'https://ads.example/'], [5, page], [6, page]].map(([frameId, url]) => ({ frameId, result: { url, login: true } }))
  chrome.scripting = { executeScript: async ({ target }) => (target.allFrames ? inner : []) }
  await assert.rejects(signInFromPopup([apple], at), { name: 'refused', vars: { provider: 'Apple' } })
  assert.deepEqual(told, [])
  assert.equal(await signInFromPopup([notion], at), true)
  assert.deepEqual(told.splice(0), ['40 clickWay Google'])
  await assert.rejects(signInFromPopup([{ ...notion, here: false }], at), { name: 'not_found' })
  // The button pressed is that of the frame that has the step, or for the popup, the page's own.
  const { sendMessage } = chrome.tabs
  const sent = []
  chrome.tabs.sendMessage = async (tab, m, to) => (m.op === 'clickWay' && sent.push(to?.frameId), sendMessage(tab, m))
  await signInFromPopup([notion], at)
  for (const tab of [46, 47]) assert.equal(await onStep(only, tab, page, { kind: 'way', ways: ['Google'], submit: true }, { frame: tab === 46 ? 0 : 7, origin: 'https://example.com' }), null)
  delete stored.used
  const framed = await onStep(only, 48, page, { kind: 'way', ways: ['Google'], submit: true }, { frame: 9, origin: 'https://example.com' })
  await fromPicker(only, 48, { ...pick, nonce: framed.nonce, way: 'Google' })
  // Where frames have it, one of them alone.
  chrome.tabs.sendMessage = async (tab, m, to) => (m.action === 'hints' ? to.frameId && { ways: ['Google'] } : m.op === 'clickWay' && sent.push(to?.frameId))
  await signInFromPopup([notion], at)
  assert.deepEqual(sent.splice(0), [0, 0, 7, 9, 5])
  // By itself, not a frame's button where the page around has that one too: the page's own step presses it.
  chrome.tabs.sendMessage = async (tab, m, to) => (m.action === 'hints' ? { kind: null, ways: ['Google'] } : m.op === 'clickWay' && sent.push(to?.frameId))
  for (const frame of [0, 8]) {
    stored.used = { 'example.com': { ...ids(alice), way: true } }
    const r = await onStep(only, 50, page, { kind: 'way', ways: ['Google'], submit: true }, { frame, origin: 'https://example.com' })
    assert.equal(Boolean(r?.nonce), frame === 8)
    forget(50)
  }
  assert.deepEqual(sent, [0])
  // A password form in a frame of a page whose own button it is: the login still goes the way it went last, or asks.
  chrome.tabs.sendMessage = async (tab, m) => (m.action === 'hints' ? { kind: null, ways: ['Google'] } : void 0)
  const inFrame = () => onStep(ops(both), 49, page, { kind: 'password', submit: true, ways: [] }, { frame: 5, origin: 'https://example.com' })
  for (const used of [undefined, { ...ids(alice), way: true }]) {
    stored.used = { 'example.com': used }
    assert.ok((await inFrame())?.nonce)
    assert.deepEqual(filled, [])
  }
  stored.used = { 'example.com': ids(alice) }
  assert.equal(await inFrame(), null)
  assert.deepEqual(filled.splice(0), ['1'])
  chrome.tabs.sendMessage = sendMessage
  for (const x of [stored, session]) for (const k of Object.keys(x)) delete x[k]
})

test("a login step in a frame of the page's own: filled there alone, and after the page's own step", async () => {
  const page = 'https://example.com/login'
  const at = { frame: 7, origin: 'https://example.com' }
  const filled = []
  const ops = { list: async () => ({ rows: [{ ...alice, here: true, kind: 'login', has_password: true }] }), fill: async (tab, _, __, id, { frame }) => void filled.push(frame) }
  const step = (tab, more = {}) => onStep(ops, tab, page, { kind: 'password', submit: true, ...more }, at)
  const sent = []
  let hints = {}
  chrome.tabs.sendMessage = async (tab, m, { frameId }) => (m.action === 'hints' ? hints : void sent.push([m.op, frameId]))
  assert.equal(await step(31), null)
  assert.deepEqual(filled, [7])
  // The page has one too: nothing till the person goes into this one, and then the list.
  hints = { kind: 'password' }
  assert.deepEqual(await step(32), { later: true })
  assert.ok((await step(32, { focused: true }))?.nonce)
  assert.deepEqual(session['picker:32'].at, at)
  assert.deepEqual(filled, [7])
  // The next step of a login picked there goes on by itself.
  session['filled:33'] = { ...ids(alice), auto: true, username: alice.username, frame: 7, at: Date.now(), steps: { username: Date.now() } }
  assert.equal(await step(33), null)
  assert.deepEqual(filled.splice(1), [7])
  // The step of the page before, answered late, leaves the frame's list alone; the page's own takes its place.
  const top = () => onStep({ list: async () => ({ rows: [alice, bob].map((r) => ({ ...r, here: true, kind: 'login', has_password: true })) }) }, 32, page, { kind: 'password', submit: true })
  urls[32] = 'https://example.com/next'
  assert.deepEqual(await top(), { later: true })
  assert.equal(session['picker:32'].at.frame, 7)
  urls[32] = page
  assert.ok((await top())?.nonce)
  assert.equal(session['picker:32'].at.frame, 0)
  assert.ok((await step(32, { focused: true }))?.nonce)
  // The page changed its address since it loaded, which a content script's sender doesn't tell: the tab does.
  urls[32] = 'https://example.com/login#in'
  const loaded = { action: 'loginStep', kind: 'password', submit: true }
  const several = { list: async () => ({ rows: [alice, bob].map((r) => ({ ...r, here: true, kind: 'login', has_password: true })) }) }
  assert.ok((await fromLoginPage(several, loaded, { tab: { id: 32, url: urls[32] }, frameId: 0, url: page, origin: at.origin }))?.nonce)
  assert.equal(session['picker:32'].at.frame, 0)
  urls[32] = page
  assert.ok((await step(32, { focused: true }))?.nonce)
  // One list in a tab: the page's takes the place of the frame's.
  sent.length = 0
  assert.ok((await onCard({ list: async () => ({ rows: [{ kind: 'card' }] }) }, 32, page, {}, { frame: 0, origin: at.origin }))?.nonce)
  assert.deepEqual(sent, [['gone', 7]])
  // Two frames that ask at once: one list, the later's.
  hints = {}
  sent.length = 0
  const ask = (tab, frame) => onStep(several, tab, page, { kind: 'password', submit: true }, { ...at, frame })
  const [first, second] = await Promise.all([ask(34, 7), ask(34, 8)])
  assert.ok(first.nonce && second.nonce)
  assert.equal(session['picker:34'].nonce, second.nonce)
  assert.deepEqual(sent, [['gone', 7]])
  // A list opened in the page puts off the step of a frame still being answered, till the person is there.
  const card = onCard({ list: async () => ({ rows: [{ kind: 'card' }] }) }, 38, page, {}, { frame: 0, origin: at.origin })
  const slow = { list: () => card.then(several.list) }
  assert.deepEqual(await onStep(slow, 38, page, { kind: 'password', submit: true }, at), { later: true })
  delete chrome.tabs.sendMessage
})

test("Never here that couldn't be kept says so", async () => {
  const { set } = chrome.storage.local
  chrome.storage.local.set = async () => Promise.reject(new Error('full'))
  session['picker:40'] = { nonce: 'n', kind: 'password', at: { frame: 0, origin: 'https://example.com' } }
  urls[40] = 'https://example.com/login'
  await assert.rejects(fromPicker({}, 40, { nonce: 'n', op: 'never' }), /full/)
  assert.ok(session['picker:40'])
  chrome.storage.local.set = set
})

test('Never here: no list, of logins or of cards, and no prompt while locked, on that site alone; a login still signs in', async () => {
  const rows = (...r) => ({ list: async () => ({ rows: r.map((x) => ({ ...x, here: true, kind: 'login', has_password: true })) }), fill: async (tab, _, __, id) => void filled.push(id) })
  const locked = { list: async () => { throw Object.assign(new Error(), { name: 'locked' }) } }
  const filled = []
  const step = (ops, page, tab) => onStep(ops, tab, page, { kind: 'password', submit: true })
  stored.never = { 'example.com': 1 }
  assert.equal(await step(rows(alice, bob), 'https://www.example.com/', 41), null)
  assert.equal(await step(locked, 'https://example.com/', 42), null)
  assert.equal(await onCard({ list: async () => ({ rows: [{ kind: 'card' }] }) }, 43, 'https://example.com/'), null)
  assert.ok((await step(rows(alice, bob), 'https://example.org/', 44))?.nonce)
  assert.deepEqual(filled, [])
  await step(rows(alice), 'https://example.com/', 45)
  assert.deepEqual(filled, ['1'])
  delete stored.never
})

test('a private window: the login last used outside it decides nothing, and none is remembered there', async () => {
  await setUsed(1, 'example.com', ids(alice))
  assert.equal(choose([alice, bob], {}, null, await lastUsed(1, 'example.com')), alice)
  assert.equal(choose([alice, bob], {}, null, await lastUsed(2, 'example.com')), null)
  await setUsed(2, 'example.com', ids(bob))
  assert.deepEqual(await lastUsed(1, 'example.com'), ids(alice))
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

test('a card field: the list when there are cards, or while locked; not with none, put off on the site, or turned off', async () => {
  const page = 'https://shop.example.com/pay'
  const ops = (rows, error) => ({ list: async () => { if (error) throw Object.assign(new Error(), { name: error }); return { rows } } })
  const some = ops([{ kind: 'login' }, { kind: 'card' }])
  assert.ok((await onCard(some, 1, page)).nonce)
  assert.ok((await onCard(ops([], 'locked'), 1, page)).nonce)
  assert.equal(await onCard(ops([], 'no_app'), 1, page), null)
  assert.equal(await onCard(ops([{ kind: 'login' }]), 1, page), null)
  stored.quiet = { 'example.com': Date.now() + 1000 }
  assert.ok((await onCard(some, 1, page)).nonce, "the site's logins put off, not its cards")
  stored.quiet = { 'card:example.com': Date.now() + 1000 }
  assert.equal(await onCard(some, 1, page), null)
  delete stored.quiet
  stored.autofill = { picker: false, auto: true, v: 2 }
  assert.equal(await onCard(some, 1, page), null)
  delete stored.autofill
})

test("the browser's own sign-in box: one login answers, and the person is asked where that isn't clear", async () => {
  const page = 'https://nas.example:8443/'
  const nas = (id) => ({ ...row(id, `user${id}`), kind: 'login', here: true, has_password: true })
  let rows = [nas('1')]
  const ops = { listFor: async () => rows }
  const shut = (name) => ({ listFor: async () => { throw Object.assign(new Error(name), { name }) } })
  const clear = () => [stored, session].forEach((o) => Object.keys(o).forEach((k) => delete o[k]))
  clear()
  assert.deepEqual(await onBox(ops, 1, page), { login: rows[0] })
  assert.deepEqual(await onBox(ops, 1, page, true), { rows }, 'led there by another site')
  assert.deepEqual(await onBox(shut('locked'), 1, page), { locked: true })
  assert.equal(await onBox(shut('app_closed'), 1, page), null)
  session.boxes = { 'https://nas.example:8443': 'failed' }
  assert.deepEqual(await onBox(ops, 1, page), { rows }, "one that didn't take isn't sent again by itself")
  session.boxes = { 'https://nas.example:8443': 'closed' }
  assert.equal(await onBox(ops, 1, page), null)
  clear()
  session['out:1'] = { site: 'nas.example', at: Date.now() }
  assert.deepEqual(await onBox(ops, 1, page), { rows }, 'right after Sign out')
  clear()
  stored.used = { 'nas.example': { key: 'a', vault: 'v', id: '2' } }
  rows = [nas('1'), nas('2'), { ...nas('3'), here: false }, { ...nas('4'), has_password: false }]
  assert.deepEqual((await onBox(ops, 1, page)).rows.map((r) => r.id), ['2', '1'])
  stored.quiet = { 'nas.example': Date.now() + 1000 }
  assert.equal(await onBox(ops, 1, page), null)
  rows = []
  assert.equal(await onBox(ops, 1, page), null)
  clear()
  rows = [nas('1')]
  stored.autofill = { auto: false, picker: false, v: 2 }
  assert.equal(await onBox(ops, 1, page), null)
  clear()
})

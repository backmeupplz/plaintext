// Settings: add and remove accounts and the security keys and passkeys that
// unlock them, unlocking with those, auto-lock, the fill shortcut.
import { PLATFORM, ask, b64, busy, bytes, el, explain, icon, keyStep, problemText, useKeys } from './lib/ui.js'

const $ = (id) => document.getElementById(id)
const FIREFOX = chrome.runtime.getURL('').startsWith('moz-extension:')

async function refresh() {
  // Paired with the app, which keeps the accounts: nothing of this browser's own to show.
  if (await appSection().catch(() => false)) return
  let st
  try {
    st = await ask('status')
  } catch (x) {
    dropUnstored()
    return $('accounts').replaceChildren(el('li', { class: 'error' }, explain(x)))
  }
  // The forms are about to go, with any passkey answer they kept.
  dropUnstored()
  $('lock').value = String(st.lockMinutes)
  $('accounts').replaceChildren(
    ...(st.accounts.length
      ? st.accounts.map((a, i) => {
          const err = el('p', { class: 'error', role: 'alert' })
          return el(
            'li',
            {},
            el(
              'div',
              { class: 'account' },
              el('div', { class: 'who' }, el('div', {}, a.username), el('div', { class: 'muted' }, `${a.server}${a.unlocked ? '' : ' · locked'}`)),
              el('button', { type: 'button', onclick: (e) => remove(a, e.currentTarget, err) }, 'Sign out'),
            ),
            err,
            keys(a, i),
          )
        })
      : [el('li', { class: 'muted' }, 'No accounts yet.')]),
  )
}

async function remove(a, btn, err) {
  if (!confirm(`Sign out of ${a.username} on ${a.server}? You'll need its Secret Key to add it again.`)) return
  busy(btn, true)
  err.textContent = ''
  try {
    const gone = await ask('remove', { key: a.key })
    for (const cred of gone?.passkeys ?? []) forgetPasskey(gone.rpId, cred)
    await refresh()
  } catch (x) {
    err.textContent = explain(x)
  } finally {
    busy(btn, false)
  }
}

// ---------- The Plaintext app on this computer (DESIGN "Unlocking through the desktop app") ----------

/** This browser's own accounts: hidden while the app's vaults fill instead. */
const ownSections = () => ['add-h', 'acc-h', 'sec-h'].map((id) => $(id).parentElement)

/** Draws the app's section; true when paired. */
async function appSection() {
  const { paired } = await ask('appState')
  // Only the Windows and Linux apps answer so far (DESIGN "Unlocking through the desktop app").
  $('app').hidden = !paired && !['win', 'linux'].includes((await chrome.runtime.getPlatformInfo()).os)
  for (const s of ownSections()) s.hidden = paired
  $('app-text').textContent = paired
    ? 'Plaintext fills from the vaults of the Plaintext app on this computer, which asks you before this browser unlocks. No password or key is kept in the browser.'
    : 'With the Plaintext app on this computer, Plaintext can fill from its vaults instead of signing in here. The app asks you before this browser unlocks, with Windows Hello or a fingerprint where it can, and no password or key is kept in the browser.'
  $('app-btn').textContent = paired ? 'Stop using the app' : 'Use the Plaintext app'
  $('app-btn').onclick = paired ? unpairApp : pairApp
  return paired
}

async function pairApp() {
  const [btn, msg, code] = [$('app-btn'), $('app-msg'), $('app-code')]
  msg.className = ''
  msg.textContent = ''
  // Right in the click: browsers grant a permission only to one.
  if (!(await chrome.permissions.request({ permissions: ['nativeMessaging'] }).catch(() => false))) {
    msg.className = 'error'
    msg.textContent = 'Plaintext needs your permission to talk to the app.'
    return
  }
  busy(btn, true)
  try {
    code.textContent = await ask('pairCode')
    code.hidden = false
    msg.textContent = 'The Plaintext app asks whether to pair with this browser. Choose Pair there only if it shows this code.'
    await ask('pairApp')
    code.hidden = true
    msg.textContent = 'Paired. Unlock from the toolbar button.'
    await refresh()
  } catch (x) {
    code.hidden = true
    msg.className = 'error'
    msg.textContent = explain(x)
  } finally {
    busy(btn, false)
  }
}

async function unpairApp() {
  if (!confirm('Stop using the Plaintext app? This browser then fills only from accounts you sign in to here.')) return
  const btn = $('app-btn')
  busy(btn, true)
  try {
    await ask('unpairApp')
    await chrome.permissions.remove({ permissions: ['nativeMessaging'] }).catch(() => {})
    $('app-msg').textContent = ''
    await refresh()
  } finally {
    busy(btn, false)
  }
}

// ---------- Security keys and passkeys (DESIGN "Security keys") ----------
// A key's kind is 'key', a security key, or 'passkey', one the computer keeps
// itself (Touch ID, Windows Hello), which may sync through the user's account.

const random = (n) => crypto.getRandomValues(new Uint8Array(n))
const url64 = (s) => s.replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
const named = (name, message) => Object.assign(new Error(message), { name })
/** What keys of these kinds are called in messages. */
const noun = (kinds) => (kinds.includes('passkey') ? (kinds.includes('key') ? 'security key or passkey' : 'passkey') : 'security key')
const cap = (s) => s[0].toUpperCase() + s.slice(1)
/** The extension's RP ID (background.js KEY_RP), for passkeys the background no longer names. */
const KEY_RP = 'plaintext.invalid'
// globalThis: a browser with WebAuthn turned off has no PublicKeyCredential, and the rest of Settings must still work.
const platformAuthenticator = globalThis.PublicKeyCredential?.isUserVerifyingPlatformAuthenticatorAvailable?.().catch(() => false) ?? Promise.resolve(false)
/** Ask the password manager to delete a passkey nothing here uses (best effort: not every browser or manager does). */
const forgetPasskey = (rpId, cred) => globalThis.PublicKeyCredential?.signalUnknownCredential?.({ rpId, credentialId: url64(cred) }).catch(() => {})
/** The add forms' drops of passkeys they made but haven't stored: nothing uses those once the form goes. */
const unstored = new Set()
const dropUnstored = () => unstored.forEach((drop) => drop())
// A tab closed or left (best effort: the browser may not send it, and Firefox has no signalUnknownCredential).
addEventListener('pagehide', dropUnstored)

/** The key's PRF output for `salt`, with its PIN (or Touch ID…), from whichever credential in `allow`
 *  ({cred, salt, kind, transports}) it holds. */
async function keySecret(rpId, allow) {
  const kinds = [...new Set(allow.map((x) => x.kind))]
  const a = await navigator.credentials.get({
    publicKey: {
      rpId,
      challenge: random(32),
      // The transports send the browser to the authenticator that holds each credential.
      allowCredentials: allow.map((x) => ({ type: 'public-key', id: bytes(x.cred), ...(x.transports && { transports: x.transports }) })),
      userVerification: 'required',
      // Only a hint: with both kinds, the browser picks.
      hints: kinds.length > 1 ? [] : kinds[0] === 'passkey' ? ['client-device'] : ['security-key'],
      timeout: 120_000,
      extensions: { prf: { evalByCredential: Object.fromEntries(allow.map((x) => [url64(x.cred), { first: bytes(x.salt) }])) } },
    },
  })
  const kind = allow.find((x) => x.cred === b64(a.rawId))?.kind
  const out = a.getClientExtensionResults().prf?.results?.first
  if (!out) throw named('no_prf', kind === 'passkey' ? 'This passkey can’t unlock Plaintext in this browser.' : 'This security key can’t unlock Plaintext. A FIDO2 key with a PIN, such as a YubiKey 5, can.')
  // authenticatorData's flags byte: 0x04 is "user verified", the PIN (or Touch ID…).
  if (!(new Uint8Array(a.response.authenticatorData)[32] & 4))
    throw named('no_uv', kind === 'passkey' ? 'Your passkey didn’t check that it’s you, so it can’t unlock Plaintext.' : 'Your security key didn’t check its PIN, so it can’t unlock Plaintext.')
  return { cred: b64(a.rawId), output: b64(out) }
}

/** A credential of `kind`, then its output (two prompts). A security key's isn't stored on
 *  the key; a passkey is (the platform's managers keep only those). */
async function makeKey(req, kind) {
  const passkey = kind === 'passkey'
  const c = await navigator.credentials.create({
    publicKey: {
      rp: { id: req.rpId, name: 'Plaintext' },
      user: { id: random(16), name: req.user, displayName: req.user },
      challenge: random(32),
      pubKeyCredParams: [
        { type: 'public-key', alg: -7 },
        { type: 'public-key', alg: -8 },
        // Some Windows Hello TPMs make only RS256; only the PRF output is used here.
        { type: 'public-key', alg: -257 },
      ],
      authenticatorSelection: {
        authenticatorAttachment: passkey ? 'platform' : 'cross-platform',
        residentKey: passkey ? 'required' : 'discouraged',
        userVerification: 'required',
      },
      excludeCredentials: req.exclude.map((id) => ({ type: 'public-key', id: bytes(id) })),
      hints: [passkey ? 'client-device' : 'security-key'],
      timeout: 120_000,
      extensions: { prf: {} },
    },
  })
  if (c.getClientExtensionResults().prf?.enabled !== true) {
    if (!passkey) throw named('no_prf', 'This security key can’t unlock Plaintext. A FIDO2 key with a PIN, such as a YubiKey 5, can.')
    forgetPasskey(req.rpId, b64(c.rawId))
    throw named('no_prf', `Your browser saved a passkey that can’t unlock Plaintext. A security key can. If your password manager lists a passkey for ${req.rpId}, you can delete it there.`)
  }
  const cred = b64(c.rawId)
  const transports = c.response.getTransports?.()
  // Nothing here will use it if the second prompt fails, or the tab goes meanwhile: don't leave it syncing in the password manager.
  const leave = () => passkey && forgetPasskey(req.rpId, cred)
  addEventListener('pagehide', leave)
  try {
    return { ...(await keySecret(req.rpId, [{ cred, salt: req.salt, kind, transports }])), transports }
  } catch (x) {
    leave()
    throw x
  } finally {
    removeEventListener('pagehide', leave)
  }
}

function keyError(x, kinds) {
  const what = noun(kinds)
  switch (x?.name) {
    case 'NotAllowedError':
      return `Your ${what} didn’t answer, or the request was cancelled. Try again.`
    case 'InvalidStateError':
      return `This ${what} already unlocks this account here.`
    case 'SecurityError':
    case 'NotSupportedError':
      return `This browser won’t let Plaintext use a ${what}. Firefox needs version 150 or later, and Plaintext needs access to all sites (in the browser’s settings for the extension).`
    default:
      return explain(x)
  }
}

/** An account's security keys and passkeys, with Remove, and a form to add either. */
function keys(a, i) {
  const msg = el('p', { class: 'muted', role: 'status', 'aria-live': 'polite' })
  const name = el('input', { type: 'text', id: `key-name-${i}`, autocomplete: 'off', spellcheck: 'false', maxlength: 64, required: true })
  const pw = el('input', { type: 'password', id: `key-pw-${i}`, autocomplete: 'current-password', required: true })
  const go = el('button', { class: 'primary', type: 'submit' })
  const intro = el('p', { class: 'muted' })
  // What the form adds, and the key's answer, kept so a wrong password (or name) doesn't ask again.
  let kind = 'key'
  let got = null
  /** Forget a kept passkey answer. Not while adding: the background may be storing it. */
  const drop = () => {
    if (go.disabled) return
    unstored.delete(drop)
    if (got && kind === 'passkey') forgetPasskey(KEY_RP, got.cred)
    got = null
  }
  const form = el(
    'form',
    {
      class: 'key-add',
      hidden: true,
      onsubmit: async (e) => {
        e.preventDefault()
        busy(go, true)
        msg.className = 'muted'
        try {
          if (!got) {
            msg.textContent = kind === 'passkey' ? `Use ${PLATFORM.how ?? PLATFORM.name} when your browser asks. It asks twice.` : 'Type your security key’s PIN and touch it when your browser asks. It asks twice.'
            got = await makeKey(await ask('keyAdding', { key: a.key, name: name.value, kind }), kind)
            if (kind === 'passkey') unstored.add(drop)
          }
          msg.textContent = 'Adding…'
          await ask('addKey', { key: a.key, name: name.value, kind, password: pw.value, ...got })
          // In use now: switching the form, or a redraw, must not forget it.
          got = null
          unstored.delete(drop)
          refresh()
        } catch (x) {
          // No answer from the background, which may have stored it before it stopped: kept, it could be forgotten while in use.
          if (x?.name === 'busy') {
            got = null
            unstored.delete(drop)
          }
          msg.className = 'error'
          msg.textContent = keyError(x, [kind])
        } finally {
          busy(go, false)
        }
      },
    },
    intro,
    el('label', { for: name.id }, 'Name for this key'),
    name,
    el('label', { for: pw.id }, `Password for ${a.username}`),
    pw,
    go,
  )
  /** Open the form for `k`, or close it if it's open for `k` already. */
  const open = (k) => {
    // Not while adding: the kept answer is about to be stored, and must be neither dropped nor forgotten.
    if (go.disabled) return
    if (!form.hidden && kind === k) return (form.hidden = true)
    if (kind !== k) {
      drop()
      kind = k
      msg.textContent = ''
      name.value = k === 'passkey' ? cap(PLATFORM.name.replace(/^a /, '')) : ''
    }
    name.placeholder = k === 'passkey' ? '' : 'YubiKey'
    go.textContent = k === 'passkey' ? `Add ${PLATFORM.name}` : 'Add key'
    intro.textContent =
      k === 'passkey'
        ? `Your browser can save a passkey that unlocks ${a.username} here instead of your Plaintext password${PLATFORM.how ? `, with ${PLATFORM.how}` : ''}. It may sync to your other devices through your ${PLATFORM.sync}. Your Plaintext password still works, and it’s needed to sign in anywhere else.`
        : `Your security key can unlock ${a.username} here instead of the password, with its PIN and a touch. Your password still works, and it’s needed to sign in anywhere else.`
    form.hidden = false
    name.focus()
  }
  // Offered only where the browser has an authenticator of the computer's own.
  const addPasskey = el('button', { type: 'button', class: 'add-passkey', hidden: true, onclick: () => open('passkey') }, icon('key-round'), `Add ${PLATFORM.name}`)
  platformAuthenticator.then((ok) => (addPasskey.hidden = !ok))
  const remove = async (k, btn) => {
    busy(btn, true)
    try {
      // Read now, not from when the list was drawn: the account may have been locked or unlocked since.
      const now = (await ask('status')).accounts.find((x) => x.key === a.key)?.keys.find((x) => x.name === k.name)?.now
      const locks = now ? `, and since ${a.username} is unlocked with it, removing it locks ${a.username} now` : ''
      if (!confirm(`Remove ${k.name}? It won’t unlock ${a.username} here any more${locks}.`)) return
      const gone = await ask('removeKey', { key: a.key, name: k.name })
      if (gone?.kind === 'passkey') forgetPasskey(gone.rpId, gone.cred)
      await refresh()
    } catch (x) {
      msg.className = 'error'
      msg.textContent = explain(x)
    } finally {
      busy(btn, false)
    }
  }
  return el(
    'div',
    { class: 'keys' },
    a.keys.map((k) =>
      el(
        'div',
        { class: 'key' },
        icon('key-round'),
        el('div', { class: 'who' }, k.name, el('span', { class: 'muted' }, ` · added ${new Date(k.added).toLocaleDateString()}`)),
        el('button', { type: 'button', 'aria-label': `Remove ${noun([k.kind])} ${k.name}`, onclick: (e) => remove(k, e.currentTarget) }, 'Remove'),
      ),
    ),
    addPasskey,
    el('button', { type: 'button', class: 'add-key', onclick: () => open('key') }, icon('key-round'), 'Add a security key'),
    form,
    msg,
  )
}

// The popup hands unlocking with a key to this tab (#unlock, or #unlock=<account>
// for one account), since the browser's prompt for the key would close the popup.
let unlockGot = null
// The kinds of key unlockGot came from, for an error after a renewal.
let unlockKinds = []
const unlockOnly = new URLSearchParams(location.hash.slice(1)).get('unlock')
$('unlock').hidden = unlockOnly === null
let use = useKeys([])
/** What's left to unlock here with a key, with the tab's wording to match its kinds. */
async function keyUnlocking() {
  const req = await ask('keyUnlocking', { key: unlockOnly || undefined })
  const kinds = req.allow.map((x) => x.kind)
  if (kinds.length) {
    const passkey = `Use ${PLATFORM.how ?? PLATFORM.name} when your browser asks.`
    const key = 'Type your key’s PIN and touch it when your browser asks.'
    $('unlock-h').textContent = useKeys(kinds).replace(/^Use /, 'Unlock with ').replace('my ', 'your ')
    $('unlock-hint').textContent = kinds.includes('passkey') ? (kinds.includes('key') ? `${passkey} For a security key, type its PIN and touch it.` : passkey) : key
    use = useKeys(kinds)
    if ($('unlock-pw').hidden) $('unlock-btn').textContent = use
  }
  return req
}
if (unlockOnly !== null) keyUnlocking().catch(() => {})
// Once nothing was left to unlock the button went; back here after a lock, it returns.
async function offerAgain() {
  const btn = $('unlock-btn')
  if ($('unlock').hidden || !btn.hidden || document.visibilityState !== 'visible') return
  if (!(await keyUnlocking()).allow.length || !btn.hidden) return
  btn.hidden = false
  $('unlock-msg').className = 'muted'
  $('unlock-msg').textContent = ''
}
addEventListener('focus', offerAgain)
document.addEventListener('visibilitychange', offerAgain)
$('unlock-form').addEventListener('submit', async (e) => {
  e.preventDefault()
  const [msg, btn, pw] = [$('unlock-msg'), $('unlock-btn'), $('unlock-password')]
  busy(btn, true)
  msg.className = 'muted'
  msg.textContent = ''
  let kinds = unlockKinds
  try {
    // A saved answer may only renew the key's session (with the password): if
    // another tab renewed it meanwhile, it must not unlock without the PIN.
    const renew = !!unlockGot
    if (!unlockGot) {
      const req = await keyUnlocking()
      kinds = unlockKinds = req.allow.map((x) => x.kind)
      if (!req.allow.length) throw named('none', unlockOnly ? 'This account is unlocked already, or no key unlocks it here.' : 'No locked account here unlocks with a security key or passkey.')
      unlockGot = await keySecret(req.rpId, req.allow)
    }
    msg.textContent = 'Unlocking…'
    const r = await ask('unlockKey', { ...unlockGot, password: pw.value, renew })
    unlockGot = null
    pw.value = ''
    $('unlock-pw').hidden = true
    btn.textContent = use
    // Unlocked either way: not knowing what's left mustn't read as a failure.
    const more = (await keyUnlocking().catch(() => null))?.allow.length > 0
    const notes = notesOf(r).join(' ')
    msg.className = ''
    msg.textContent = `Unlocked ${r.username} on ${new URL(r.server).host}. ${more ? 'Unlock another account the same way, or close this tab.' : 'You can close this tab.'}${notes ? ` ${notes}` : ''}`
    btn.hidden = !more
    refresh()
  } catch (x) {
    msg.className = 'error'
    msg.textContent = keyError(x, kinds)
    // Kept only for the password the renewal needs: kept after anything else, the key's
    // answer would let a later click unlock without the PIN.
    if (x?.name === 'password_needed' || (!$('unlock-pw').hidden && x?.name === 'tampered')) {
      $('unlock-pw').hidden = false
      btn.textContent = 'Unlock'
      pw.focus()
    } else {
      unlockGot = null
      pw.value = ''
      $('unlock-pw').hidden = true
      btn.textContent = use
    }
  } finally {
    busy(btn, false)
  }
})

$('add').addEventListener('submit', (e) => {
  e.preventDefault()
  const msg = $('add-msg')
  const btn = $('add-btn')
  let url
  try {
    url = new URL($('server').value.trim())
    if (!/^https?:$/.test(url.protocol)) throw new Error()
  } catch {
    msg.className = 'error'
    msg.textContent = 'Enter the server address, starting with https://.'
    return
  }
  busy(btn, true)
  msg.className = 'muted'
  msg.textContent = 'Signing in… this takes a few seconds.'
  ask('add', { server: url.href, secretKey: $('sk').value, password: $('pw').value })
    .then(function signedIn(r) {
      msg.className = ''
      // The account needs its security key: ask it here (or approve on the server's page).
      if (r.error === 'key_needed') {
        msg.textContent = ''
        return $('key-step').replaceChildren(keyStep(r, (done) => ($('key-step').replaceChildren(), signedIn(done))))
      }
      msg.textContent = `Signed in as ${r.username}.${notesOf(r).length ? ` ${notesOf(r).join(' ')}` : ''}`
      $('add').reset()
      refresh()
    })
    .catch((x) => {
      msg.className = 'error'
      msg.textContent = explain(x)
    })
    .finally(() => busy(btn, false))
})

// The popup hands a sign-in waiting for the security key to this tab, since the
// browser's prompt for the key would close the popup.
const handed = new URLSearchParams(location.hash.slice(1)).get('signin')
if (handed) {
  const step = $('signin-step')
  $('signin').hidden = false
  ask('awaitingKey')
    .then((waits) => {
      const w = waits.find((x) => x.key === handed)
      if (!w) return step.replaceChildren(el('p', { class: 'error' }, 'This sign-in took too long. Unlock Plaintext again to start over.'))
      step.replaceChildren(
        keyStep(w, (r) => {
          const notes = notesOf(r).join(' ')
          step.replaceChildren(el('p', {}, `Signed in as ${r.username}. You can close this tab.${notes ? ` ${notes}` : ''}`))
          refresh()
        }),
      )
    })
    .catch((x) => step.replaceChildren(el('p', { class: 'error' }, explain(x))))
}

$('lock').addEventListener('change', () => {
  $('lock-msg').textContent = ''
  ask('settings', { lockMinutes: $('lock').value }).catch((x) => {
    $('lock-msg').textContent = explain(x)
    // Show what's still in effect, not the choice that didn't save.
    ask('status').then((st) => ($('lock').value = String(st.lockMinutes)), () => {})
  })
})

chrome.commands.getAll().then((cmds) => {
  const keys = cmds.find((c) => c.name === 'fill')?.shortcut
  const where = FIREFOX ? 'about:addons (Manage Extension Shortcuts)' : 'chrome://extensions/shortcuts'
  $('shortcut').textContent = keys
    ? `Press ${keys} on a login page to fill the best matching login. You can change the shortcut in ${where}.`
    : `Set a shortcut to fill the best matching login in ${where}.`
})

refresh()

/** What sign-in or unlock said, without the server's notice: the popup shows that, with its OK. */
function notesOf(r) {
  return r.problems.filter((p) => !p.notice).map((p) => problemText(p.text))
}

// Settings: add and remove accounts and the security keys that unlock them,
// unlocking with such a key, auto-lock, the fill shortcut.
import { ask, b64, busy, bytes, el, explain, icon, keyStep, problemText } from './lib/ui.js'

const $ = (id) => document.getElementById(id)
const FIREFOX = chrome.runtime.getURL('').startsWith('moz-extension:')

async function refresh() {
  let st
  try {
    st = await ask('status')
  } catch (x) {
    return $('accounts').replaceChildren(el('li', { class: 'error' }, explain(x)))
  }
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
    await ask('remove', { key: a.key })
    await refresh()
  } catch (x) {
    err.textContent = explain(x)
  } finally {
    busy(btn, false)
  }
}

// ---------- Security keys (DESIGN "Security keys") ----------

const random = (n) => crypto.getRandomValues(new Uint8Array(n))
const url64 = (s) => s.replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
const named = (name, message) => Object.assign(new Error(message), { name })

/** The key's PRF output for `salt`, with its PIN, from whichever credential in `allow` ({cred, salt}) it holds. */
async function keySecret(rpId, allow) {
  const a = await navigator.credentials.get({
    publicKey: {
      rpId,
      challenge: random(32),
      allowCredentials: allow.map((x) => ({ type: 'public-key', id: bytes(x.cred) })),
      userVerification: 'required',
      hints: ['security-key'],
      timeout: 120_000,
      extensions: { prf: { evalByCredential: Object.fromEntries(allow.map((x) => [url64(x.cred), { first: bytes(x.salt) }])) } },
    },
  })
  const out = a.getClientExtensionResults().prf?.results?.first
  if (!out) throw named('no_prf', 'This security key can’t unlock Plaintext. A FIDO2 key with a PIN, such as a YubiKey 5, can.')
  // authenticatorData's flags byte: 0x04 is "user verified", the PIN.
  if (!(new Uint8Array(a.response.authenticatorData)[32] & 4)) throw named('no_uv', 'Your security key didn’t check its PIN, so it can’t unlock Plaintext.')
  return { cred: b64(a.rawId), output: b64(out) }
}

/** A credential that isn't stored on the key, then its output (two touches, with the PIN). */
async function makeKey(req) {
  const c = await navigator.credentials.create({
    publicKey: {
      rp: { id: req.rpId, name: 'Plaintext' },
      user: { id: random(16), name: req.user, displayName: req.user },
      challenge: random(32),
      pubKeyCredParams: [
        { type: 'public-key', alg: -7 },
        { type: 'public-key', alg: -8 },
      ],
      authenticatorSelection: { authenticatorAttachment: 'cross-platform', residentKey: 'discouraged', userVerification: 'required' },
      excludeCredentials: req.exclude.map((id) => ({ type: 'public-key', id: bytes(id) })),
      hints: ['security-key'],
      timeout: 120_000,
      extensions: { prf: {} },
    },
  })
  if (c.getClientExtensionResults().prf?.enabled !== true) throw named('no_prf', 'This security key can’t unlock Plaintext. A FIDO2 key with a PIN, such as a YubiKey 5, can.')
  return keySecret(req.rpId, [{ cred: b64(c.rawId), salt: req.salt }])
}

function keyError(x) {
  switch (x?.name) {
    case 'NotAllowedError':
      return 'Your security key didn’t answer, or the request was cancelled. Try again.'
    case 'InvalidStateError':
      return 'This security key already unlocks this account here.'
    case 'SecurityError':
    case 'NotSupportedError':
      return 'This browser won’t let Plaintext use a security key. Firefox needs version 150 or later, and Plaintext needs access to all sites (in the browser’s settings for the extension).'
    default:
      return explain(x)
  }
}

/** An account's security keys, with Remove, and a form to add one. */
function keys(a, i) {
  const msg = el('p', { class: 'muted', role: 'status', 'aria-live': 'polite' })
  const name = el('input', { type: 'text', id: `key-name-${i}`, autocomplete: 'off', spellcheck: 'false', placeholder: 'YubiKey', maxlength: 64, required: true })
  const pw = el('input', { type: 'password', id: `key-pw-${i}`, autocomplete: 'current-password', required: true })
  const go = el('button', { class: 'primary', type: 'submit' }, 'Add key')
  // The key's answer, kept so a wrong password (or name) doesn't ask the key again.
  let got = null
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
            msg.textContent = 'Type your security key’s PIN and touch it when your browser asks. It asks twice.'
            got = await makeKey(await ask('keyAdding', { key: a.key, name: name.value }))
          }
          msg.textContent = 'Adding…'
          await ask('addKey', { key: a.key, name: name.value, password: pw.value, ...got })
          refresh()
        } catch (x) {
          msg.className = 'error'
          msg.textContent = keyError(x)
        } finally {
          busy(go, false)
        }
      },
    },
    el('p', { class: 'muted' }, `Your security key can unlock ${a.username} here instead of the password, with its PIN and a touch. Your password still works, and it’s needed to sign in anywhere else.`),
    el('label', { for: name.id }, 'Name for this key'),
    name,
    el('label', { for: pw.id }, `Password for ${a.username}`),
    pw,
    go,
  )
  const remove = async (k, btn) => {
    busy(btn, true)
    try {
      // Read now, not from when the list was drawn: the account may have been locked or unlocked since.
      const now = (await ask('status')).accounts.find((x) => x.key === a.key)?.keys.find((x) => x.name === k.name)?.now
      const locks = now ? `, and since ${a.username} is unlocked with it, removing it locks ${a.username} now` : ''
      if (!confirm(`Remove ${k.name}? It won’t unlock ${a.username} here any more${locks}.`)) return
      await ask('removeKey', { key: a.key, name: k.name })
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
        el('button', { type: 'button', 'aria-label': `Remove security key ${k.name}`, onclick: (e) => remove(k, e.currentTarget) }, 'Remove'),
      ),
    ),
    el('button', { type: 'button', class: 'add-key', onclick: () => ((form.hidden = !form.hidden), form.hidden || name.focus()) }, icon('key-round'), 'Add a security key'),
    form,
    msg,
  )
}

// The popup hands unlocking with a security key to this tab (#unlock, or
// #unlock=<account> for one account), since the browser's prompt for the key
// would close the popup.
let unlockGot = null
const unlockOnly = new URLSearchParams(location.hash.slice(1)).get('unlock')
$('unlock').hidden = unlockOnly === null
const keyUnlocking = () => ask('keyUnlocking', { key: unlockOnly || undefined })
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
  try {
    // A saved answer may only renew the key's session (with the password): if
    // another tab renewed it meanwhile, it must not unlock without the PIN.
    const renew = !!unlockGot
    if (!unlockGot) {
      const req = await keyUnlocking()
      if (!req.allow.length) throw named('none', unlockOnly ? 'This account is unlocked already, or no security key unlocks it here.' : 'No locked account here unlocks with a security key.')
      unlockGot = await keySecret(req.rpId, req.allow)
    }
    msg.textContent = 'Unlocking…'
    const r = await ask('unlockKey', { ...unlockGot, password: pw.value, renew })
    unlockGot = null
    pw.value = ''
    $('unlock-pw').hidden = true
    btn.textContent = 'Use my security key'
    // Unlocked either way: not knowing what's left mustn't read as a failure.
    const more = (await keyUnlocking().catch(() => null))?.allow.length > 0
    const notes = r.problems.map((p) => problemText(p.text)).join(' ')
    msg.className = ''
    msg.textContent = `Unlocked ${r.username} on ${new URL(r.server).host}. ${more ? 'Use your key again for another account, or close this tab.' : 'You can close this tab.'}${notes ? ` ${notes}` : ''}`
    btn.hidden = !more
    refresh()
  } catch (x) {
    msg.className = 'error'
    msg.textContent = keyError(x)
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
      btn.textContent = 'Use my security key'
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
      msg.textContent = `Signed in as ${r.username}.${r.problems.length ? ` ${r.problems.map((p) => problemText(p.text)).join(' ')}` : ''}`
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
          const notes = r.problems.map((p) => problemText(p.text)).join(' ')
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

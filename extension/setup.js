// Settings: add and remove accounts and the security keys and passkeys that
// unlock them, unlocking with those, auto-lock, the fill shortcut.
import { PLATFORM, ask, busy, el, explain, forgetPasskey, icon, keyError as sharedKeyError, keySecret, keyStep, makeKey, named, platformAuthenticator, problemText, relay, sendFeedback, useKeys } from './lib/ui.js'
import { LANG, LANGS, LOCALE, choose, chosen, t } from './lib/i18n.js'

const $ = (id) => document.getElementById(id)
const FIREFOX = chrome.runtime.getURL('').startsWith('moz-extension:')
/** The accounts' servers, for *Send feedback*'s "Plaintext Cloud or self-hosted" line. */
let servers = []
$('version').textContent = chrome.runtime.getManifest().version
$('feedback').onclick = () =>
  sendFeedback({ platform: 'Extension', version: chrome.runtime.getManifest().version, servers }, (text, action) =>
    $('feedback-note').replaceChildren(text, ' ', action ? el('button', { type: 'button', class: 'link', onclick: action.run }, action.label) : ''),
  )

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
  servers = st.accounts.map((a) => a.server)
  $('lock').value = String(st.lockMinutes)
  $('clip').value = String(st.clipboardSeconds)
  $('new-exact').checked = st.newExact
  $('passkeys').checked = st.passkeys
  $('passkey-pick').checked = st.passkeyPick
  pickRow()
  if ($('pin-form').hidden) $('pin').checked = st.pinOn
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
              el('div', { class: 'who' }, el('div', {}, a.username), el('div', { class: 'muted' }, a.unlocked ? a.server : t('{server} · locked', { server: a.server }))),
              el('button', { type: 'button', onclick: (e) => remove(a, e.currentTarget, err) }, t('Sign out')),
            ),
            err,
            keys(a, i),
          )
        })
      : [el('li', { class: 'muted' }, t('No accounts yet.'))]),
  )
}

async function remove(a, btn, err) {
  if (!confirm(t("Sign out of {name} on {server}? You'll need its Secret Key to add it again.", { name: a.username, server: a.server }))) return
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
  // The Windows, Linux and Mac apps answer (DESIGN "Unlocking through the desktop app"); without one, pairing says
  // the app can't be found.
  $('app').hidden = !paired && !['win', 'linux', 'mac'].includes((await chrome.runtime.getPlatformInfo()).os)
  for (const s of ownSections()) s.hidden = paired
  // Paired, passkeys stay in the app (on Linux, and on Windows as the portable zip, it answers the page, elsewhere as the system's provider). Firefox for
  // Android has no windows to ask in.
  $('passkeys-row').hidden = paired || !chrome.windows || (await chrome.runtime.getPlatformInfo()).os === 'android'
  $('app-text').textContent = paired
    ? t('Plaintext fills from the vaults of the Plaintext app on this computer, which asks you before this browser unlocks. No password or key is kept in the browser.')
    : t('With the Plaintext app on this computer, Plaintext can fill from its vaults instead of signing in here. The app asks you before this browser unlocks, with Windows Hello or a fingerprint where it can, and no password or key is kept in the browser.')
  $('app-btn').textContent = paired ? t('Stop using the app') : t('Use the Plaintext app')
  $('app-btn').onclick = paired ? unpairApp : pairApp
  return paired
}

async function pairApp() {
  const [btn, msg, code] = [$('app-btn'), $('app-msg'), $('app-code')]
  msg.className = ''
  msg.textContent = ''
  // Right in the click: browsers grant a permission only to one.
  if (location.hash !== '#pair' && !(await chrome.permissions.request({ permissions: ['nativeMessaging'] }).catch(() => false))) {
    msg.className = 'error'
    msg.textContent = t('Plaintext needs your permission to talk to the app.')
    return
  }
  // Just granted: Chrome lets only a page loaded since talk to the app, so this one loads again and goes on.
  if (!chrome.runtime.sendNativeMessage && location.hash !== '#pair') {
    location.hash = 'pair'
    return location.reload()
  }
  busy(btn, true)
  try {
    // The app may ask to be unlocked first. Wait for the code: a pairing prompt that's up before it shows here may
    // be another program's.
    msg.textContent = t("Plaintext may ask you to unlock it first. Don't choose Pair there until a code shows here.")
    code.textContent = await ask('pairCode')
    code.hidden = false
    msg.textContent = t('The Plaintext app asks whether to pair with this browser. Choose Pair there only if it shows this code.')
    await ask('pairApp')
    code.hidden = true
    msg.textContent = t('Paired. Unlock from the toolbar button.')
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
  if (!confirm(t('Stop using the Plaintext app? This browser then fills only from accounts you sign in to here.'))) return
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

const cap = (s) => s[0].toUpperCase() + s.slice(1)
/** The add button for the computer's own authenticator (PLATFORM.name). */
const addPlatform = () => (PLATFORM.name === 'Windows Hello' ? t('Add Windows Hello') : t('Add a passkey'))
/** The extension's RP ID (background.js KEY_RP), for passkeys the background no longer names. */
const KEY_RP = 'plaintext.invalid'
const passkeyOffered = platformAuthenticator()
/** The add forms' drops of passkeys they made but haven't stored: nothing uses those once the form goes. */
const unstored = new Set()
const dropUnstored = () => unstored.forEach((drop) => drop())
// A tab closed or left (best effort: the browser may not send it, and Firefox has no signalUnknownCredential).
addEventListener('pagehide', dropUnstored)

const keyError = (x, kinds) => sharedKeyError(x, kinds, ` ${t('Firefox needs version 150 or later, and Plaintext needs access to all sites (in the browser’s settings for the extension).')}`)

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
            msg.textContent = kind === 'passkey' ? (PLATFORM.how ? t('Use {how} when your browser asks. It asks twice.', { how: t(PLATFORM.how) }) : t('Use a passkey when your browser asks. It asks twice.')) : t('Type your security key’s PIN and touch it when your browser asks. It asks twice.')
            got = await makeKey(await ask('keyAdding', { key: a.key, name: name.value, kind }), kind)
            if (kind === 'passkey') unstored.add(drop)
          }
          msg.textContent = t('Adding…')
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
    el('label', { for: name.id }, t('Name for this key')),
    name,
    el('label', { for: pw.id }, t('Password for {name}', { name: a.username })),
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
    go.textContent = k === 'passkey' ? addPlatform() : t('Add key')
    intro.textContent =
      k === 'passkey'
        ? PLATFORM.how
          ? t('Your browser can save a passkey that unlocks {name} here instead of your Plaintext password, with {how}. It may sync to your other devices through your {sync}. Your Plaintext password still works, and it’s needed to sign in anywhere else.', { name: a.username, how: t(PLATFORM.how), sync: t(PLATFORM.sync) })
          : t('Your browser can save a passkey that unlocks {name} here instead of your Plaintext password. It may sync to your other devices through your {sync}. Your Plaintext password still works, and it’s needed to sign in anywhere else.', { name: a.username, sync: t(PLATFORM.sync) })
        : t('Your security key can unlock {name} here instead of the password, with its PIN and a touch. Your password still works, and it’s needed to sign in anywhere else.', { name: a.username })
    form.hidden = false
    name.focus()
  }
  // Offered only where the browser has an authenticator of the computer's own.
  const addPasskey = el('button', { type: 'button', class: 'add-passkey', hidden: true, onclick: () => open('passkey') }, icon('key-round'), addPlatform())
  passkeyOffered.then((ok) => (addPasskey.hidden = !ok))
  const remove = async (k, btn) => {
    busy(btn, true)
    try {
      // Read now, not from when the list was drawn: the account may have been locked or unlocked since.
      const now = (await ask('status')).accounts.find((x) => x.key === a.key)?.keys.find((x) => x.name === k.name)?.now
      const vars = { key: k.name, name: a.username }
      if (!confirm(now ? t('Remove {key}? It won’t unlock {name} here any more, and since {name} is unlocked with it, removing it locks {name} now.', vars) : t('Remove {key}? It won’t unlock {name} here any more.', vars))) return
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
        el('div', { class: 'who' }, k.name, el('span', { class: 'muted' }, ` · ${t('added {date}', { date: new Date(k.added).toLocaleDateString(LOCALE) })}`)),
        el('button', { type: 'button', 'aria-label': k.kind === 'passkey' ? t('Remove passkey {name}', { name: k.name }) : t('Remove security key {name}', { name: k.name }), onclick: (e) => remove(k, e.currentTarget) }, t('Remove')),
      ),
    ),
    addPasskey,
    el('button', { type: 'button', class: 'add-key', onclick: () => open('key') }, icon('key-round'), t('Add a security key')),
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
    const passkey = PLATFORM.how ? t('Use {how} when your browser asks.', { how: t(PLATFORM.how) }) : t('Use a passkey when your browser asks.')
    const key = t('Type your key’s PIN and touch it when your browser asks.')
    $('unlock-h').textContent = kinds.includes('passkey')
      ? PLATFORM.name === 'Windows Hello'
        ? kinds.includes('key') ? t('Unlock with Windows Hello or your security key') : t('Unlock with Windows Hello')
        : kinds.includes('key') ? t('Unlock with a passkey or your security key') : t('Unlock with a passkey')
      : t('Unlock with your security key')
    $('unlock-hint').textContent = kinds.includes('passkey') ? (kinds.includes('key') ? `${passkey} ${t('For a security key, type its PIN and touch it.')}` : passkey) : key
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
      if (!req.allow.length) throw named('none', unlockOnly ? t('This account is unlocked already, or no key unlocks it here.') : t('No locked account here unlocks with a security key or passkey.'))
      unlockGot = await keySecret(req.rpId, req.allow)
    }
    msg.textContent = t('Unlocking…')
    const r = await ask('unlockKey', { ...unlockGot, password: pw.value, renew })
    unlockGot = null
    pw.value = ''
    $('unlock-pw').hidden = true
    btn.textContent = use
    // Unlocked either way: not knowing what's left mustn't read as a failure.
    const more = (await keyUnlocking().catch(() => null))?.allow.length > 0
    const notes = notesOf(r).join(' ')
    msg.className = ''
    msg.textContent = `${t('Unlocked {name} on {server}.', { name: r.username, server: new URL(r.server).host })} ${more ? t('Unlock another account the same way, or close this tab.') : t('You can close this tab.')}${notes ? ` ${notes}` : ''}`
    btn.hidden = !more
    refresh()
  } catch (x) {
    msg.className = 'error'
    msg.textContent = keyError(x, kinds)
    // Kept only for the password the renewal needs: kept after anything else, the key's
    // answer would let a later click unlock without the PIN.
    if (x?.name === 'password_needed' || (!$('unlock-pw').hidden && x?.name === 'tampered')) {
      $('unlock-pw').hidden = false
      btn.textContent = t('Unlock')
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

// Signing in by showing a code to a phone (or scanning the kit's) is the full view's, on the same accounts.
$('by-code').onclick = () => chrome.tabs.create({ url: chrome.runtime.getURL('app.html#signin') })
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
    msg.textContent = t('Enter the server address, starting with https://.')
    return
  }
  busy(btn, true)
  msg.className = 'muted'
  msg.textContent = t('Signing in… this takes a few seconds.')
  ask('add', { server: url.href, secretKey: $('sk').value, password: $('pw').value })
    .then(function signedIn(r) {
      msg.className = ''
      // The account needs its security key: ask it here (or approve on the server's page).
      if (r.error === 'key_needed') {
        msg.textContent = ''
        return $('key-step').replaceChildren(keyStep(r, (done) => ($('key-step').replaceChildren(), signedIn(done))))
      }
      msg.textContent = `${t('Signed in as {name}.', { name: r.username })}${notesOf(r).length ? ` ${notesOf(r).join(' ')}` : ''}`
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
      if (!w) return step.replaceChildren(el('p', { class: 'error' }, t('This sign-in took too long. Unlock Plaintext again to start over.')))
      step.replaceChildren(
        keyStep(w, (r) => {
          const notes = notesOf(r).join(' ')
          step.replaceChildren(el('p', {}, `${t('Signed in as {name}. You can close this tab.', { name: r.username })}${notes ? ` ${notes}` : ''}`))
          refresh()
        }),
      )
    })
    .catch((x) => step.replaceChildren(el('p', { class: 'error' }, explain(x))))
}

// The choices the web app's Settings offer (web/core.js CLEAR_CHOICES); the Plaintext app, once paired, keeps its own.
$('clip').replaceChildren(...[[30, t('After 30 seconds')], [90, t('After 90 seconds')], [300, t('After {n} minutes', { n: 5 })]].map(([s, l]) => el('option', { value: s }, l)))
$('clip').addEventListener('change', () => {
  $('clip-msg').textContent = ''
  ask('settings', { clipboardSeconds: $('clip').value }).catch((x) => {
    $('clip-msg').textContent = explain(x)
    ask('status').then((st) => ($('clip').value = String(st.clipboardSeconds)), () => {})
  })
})
// Chrome and Edge tell the background when the screen locks (background.js, chrome.idle); Firefox may not, nor Chromium
// on a Linux desktop without the screensaver D-Bus service (sway, Hyprland), so there it is not promised.
const tellsLock = !FIREFOX && !/Linux/.test(navigator.userAgent)
$('lock').replaceChildren(
  ...[1, 5, 10, 30, 60, 240].map((m) => el('option', { value: m }, m < 60 ? t('After {n} minutes', { n: m }) : t('After {n} hours', { n: m / 60 }))),
  ...(tellsLock ? [el('option', { value: -1 }, t('When this device locks'))] : []),
)
$('locks').textContent = !tellsLock ? t('Plaintext also locks when you quit the browser.') : `${t('Plaintext also locks when you quit the browser.')} ${t('Plaintext also locks when you lock the screen.')}`

// Unlock with a PIN (background.js `setPin`): the switch opens the form, and is on once the PIN is set.
const pinForm = (show) => {
  $('pin-form').hidden = !show
  $('pin-form').reset()
  if (show) $('pin-pw').focus()
}
$('pin').addEventListener('change', () => {
  $('pin-msg').textContent = ''
  if ($('pin').checked) return pinForm(true)
  // Never turned on: only the form goes.
  if (!$('pin-form').hidden) return pinForm(false)
  ask('clearPin').catch((x) => {
    $('pin-msg').textContent = explain(x)
    $('pin').checked = true
  })
})
$('pin-form').addEventListener('submit', async (e) => {
  e.preventDefault()
  const msg = $('pin-msg')
  msg.textContent = ''
  if ($('pin-new').value !== $('pin-again').value) return (msg.textContent = t("The two PINs don't match."))
  busy($('pin-btn'), true)
  try {
    await ask('setPin', { password: $('pin-pw').value, pin: $('pin-new').value })
    pinForm(false)
  } catch (x) {
    msg.textContent = explain(x)
  } finally {
    busy($('pin-btn'), false)
  }
})

$('new-exact').addEventListener('change', () => {
  $('new-exact-msg').textContent = ''
  ask('settings', { newExact: $('new-exact').checked }).catch((x) => {
    $('new-exact-msg').textContent = explain(x)
    $('new-exact').checked = !$('new-exact').checked
  })
})

$('passkeys').addEventListener('change', () => {
  $('fill-msg').textContent = ''
  ask('settings', { passkeys: $('passkeys').checked }).catch((x) => {
    $('fill-msg').textContent = explain(x)
    $('passkeys').checked = !$('passkeys').checked
    pickRow()
  })
  pickRow()
})
/** Not in Firefox, which can't tell whether the page covers the list, so a pick there is always asked about. */
function pickRow() {
  $('passkey-pick-row').hidden = $('passkeys-row').hidden || !$('passkeys').checked || !('isVisible' in IntersectionObserverEntry.prototype)
}

$('passkey-pick').addEventListener('change', () => {
  $('fill-msg').textContent = ''
  ask('settings', { passkeyPick: $('passkey-pick').checked }).catch((x) => {
    $('fill-msg').textContent = explain(x)
    $('passkey-pick').checked = !$('passkey-pick').checked
  })
})

$('lock').addEventListener('change', () => {
  $('lock-msg').textContent = ''
  ask('settings', { lockMinutes: $('lock').value }).catch((x) => {
    $('lock-msg').textContent = explain(x)
    // Show what's still in effect, not the choice that didn't save.
    ask('status').then((st) => ($('lock').value = String(st.lockMinutes)), () => {})
  })
})

// Signing in (lib/auto.js): kept in storage.local, where the background reads them, paired with the app or not.
// As lib/auto.js `defaults` (not imported: that module also acts on storage changes): both on, and an "off" saved
// before Sign in automatically turned on by default (no `v`) counts as on.
chrome.storage.local.get('autofill').then(({ autofill: s = {} }) => {
  const now = { picker: true, ...s, auto: s.v >= 2 || s.picker === false ? s.auto !== false : true }
  $('auto').checked = now.auto
  $('picker').checked = now.picker
}, () => {})
for (const id of ['auto', 'picker']) {
  $(id).addEventListener('change', () => {
    $('fill-msg').textContent = ''
    chrome.storage.local.set({ autofill: { auto: $('auto').checked, picker: $('picker').checked, v: 2 } }).catch((x) => ($('fill-msg').textContent = t('That setting wasn’t saved: {error}', { error: t(x.message) })))
  })
}

// The sites the person never wants the list on (lib/auto.js `never`), said in the list itself and undone here.
async function neverSites() {
  const { never = {} } = await chrome.storage.local.get('never')
  const sites = Object.keys(never).sort()
  $('never').hidden = !sites.length
  const again = async (site) => {
    const { never: { [site]: _, ...rest } = {} } = await chrome.storage.local.get('never')
    await chrome.storage.local.set({ never: rest })
  }
  $('never-sites').replaceChildren(
    ...sites.map((site) =>
      el('li', {}, el('div', { class: 'account' }, el('span', { class: 'who' }, site), el('button', { type: 'button', 'aria-label': t('Show the list on {site} again', { site }), onclick: () => again(site).catch((x) => ($('fill-msg').textContent = t('That setting wasn’t saved: {error}', { error: t(x.message) }))) }, t('Show again')))),
    ),
  )
}
neverSites().catch(() => {})
chrome.storage.onChanged.addListener((c, area) => area === 'local' && c.never && neverSites().catch(() => {}))

// Firefox for Android has no keyboard shortcuts, so the paragraph stays empty there.
chrome.commands?.getAll().then((cmds) => {
  const keys = cmds.find((c) => c.name === 'fill')?.shortcut
  const where = FIREFOX ? t('about:addons (Manage Extension Shortcuts)') : 'chrome://extensions/shortcuts'
  $('shortcut').textContent = keys
    ? t('Press {keys} on a login page to fill the best matching login. You can change the shortcut in {where}.', { keys, where })
    : t('Set a shortcut to fill the best matching login in {where}.', { where })
})

// Language (UI.md "Languages"): this browser's, or one chosen here, which reloads the page to speak it.
$('lang').append(el('option', { value: '' }, t('Same as this browser')), ...Object.entries(LANGS).map(([code, name]) => el('option', { value: code, lang: code }, name)))
$('lang').value = chosen() ?? ''
$('lang').addEventListener('change', () => choose($('lang').value || null))

await relay()
await refresh()
if (location.hash === '#pair') {
  const paired = $('app-btn').onclick === unpairApp
  if (!paired) await pairApp()
  history.replaceState(null, '', location.pathname)
}

/** What sign-in or unlock said, without the server's notice: the popup shows that, with its OK. */
function notesOf(r) {
  return r.problems.filter((p) => !p.notice).map(problemText)
}

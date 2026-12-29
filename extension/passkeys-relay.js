// Carries passkeys.js's requests from the page's world to the background,
// which asks the Plaintext app or, where the person turned that on, answers from
// this browser's own accounts, and the answer back (DESIGN "Passkeys in the
// browser"). Registered only then, from the start of the page, in its frames too, which ask only where the page around
// them lets them, as in the browser. Nothing here is secret: the page made the
// request and gets only its own answer.
;(() => {
  // A sandboxed page's origin is opaque, whatever its address: the browser gives it no WebAuthn, and nor does this.
  if (window.origin !== location.origin || !isSecureContext) return
  const TAG = 'plaintext-passkey'
  const to = (kind, id, answer) => postMessage({ [TAG]: kind, id, answer }, location.origin)

  function send(msg) {
    try {
      return chrome.runtime.sendMessage({ action: 'passkey', ...msg }).then((r) => r?.ok ?? null, () => null)
    } catch {
      // The extension was updated or turned off since this page loaded: the browser answers.
      return Promise.resolve(null)
    }
  }

  /** Whether every page around this frame, if it's one, is of its own origin (WebAuthn's `sameOriginWithAncestors`). */
  const same = (() => {
    try {
      for (let w = window; w !== window.top; w = w.parent) if (w.parent.location.origin !== location.origin) return false
      return true
    } catch {
      return false
    }
  })()
  /** Whether this page may make the call `op`: a frame of another origin needs the page around it to say so
   *  (`publickey-credentials-get` and `-create`), and a page can also give up its own. */
  async function allowed(op) {
    const policy = document.featurePolicy
    if (policy) return policy.allowsFeature(`publickey-credentials-${op === 'create' ? op : 'get'}`)
    // Firefox doesn't say, but it looks at the permission before the mediation, and refuses a silent one: asked that way
    // it does nothing and tells by the error. Asked to create, it would use up the person's click, so a new passkey there
    // is the browser's.
    if (same) return true
    return op !== 'create' && navigator.credentials.get({ publicKey: { challenge: new Uint8Array(16) }, mediation: 'silent' }).then(() => false, (e) => e.name === 'NotSupportedError')
  }

  /** The page in front again, or 2 seconds. */
  const front = () =>
    new Promise((resolve) => {
      if (document.hasFocus()) return resolve()
      addEventListener('focus', resolve, { once: true })
      setTimeout(resolve, 2000)
    })

  // The answer to a sign-in that waited for a pick under the login field, once there is one.
  chrome.runtime.onMessage.addListener((m, sender) => {
    // (Only the page that asked: another may be in the tab by now.)
    if (sender.id === chrome.runtime.id && !sender.tab && m?.action === 'passkeyAnswer' && m.origin === location.origin && open.delete(m.id)) to('answer', m.id, m.answer)
    return false
  })

  // Asked and not yet answered: the page leaving (reload, navigation, close) gives up on them.
  const open = new Set()
  addEventListener('pagehide', () => open.forEach((id) => send({ op: 'cancel', id })))

  addEventListener('message', (e) => {
    const m = e.data
    if (e.source !== window || typeof m?.id !== 'string') return
    if (m[TAG] === 'abort') return void (open.delete(m.id), send({ op: 'cancel', id: m.id }))
    if (m[TAG] !== 'ask') return
    if (m.op !== 'available') open.add(m.id)
    if (m.op === 'waiting') return void allowed(m.op).then((ok) => ok && open.has(m.id) && send({ op: 'waiting', data: m.data, id: m.id, same }))
    to('ack', m.id)
    // Only the page in front asks, as with the browser's own prompt. (In a frame, the focus may be in the page around it:
    // the background says then.)
    const inFront = document.hasFocus()
    const asks = m.op === 'available' || inFront || window !== window.top
    const { hasBeenActive: used = false, isActive: active = false } = navigator.userActivation ?? {}
    const answer = asks ? allowed(m.op).then((ok) => (ok ? send({ op: m.op, data: m.data, id: m.id, same, front: inFront, used, active }) : null)) : Promise.resolve(null)
    answer.then(async (a) => {
      // The browser's own prompt is next, and it answers only a page in front: Plaintext's window may still be closing.
      if (!a && m.op !== 'available' && (inFront || window === window.top)) await front()
      open.delete(m.id)
      to('answer', m.id, a)
    })
  })
})()

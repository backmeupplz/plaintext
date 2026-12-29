// Carries passkeys.js's requests from the page's world to the background,
// which asks the Plaintext app or, where the person turned that on, answers from
// this browser's own accounts, and the answer back (DESIGN "Passkeys in the
// browser"). Registered only then, top frames only, from the start of the page. Nothing here is secret: the page made the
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
    if (m.op === 'waiting') return void (open.add(m.id), send({ op: 'waiting', data: m.data, id: m.id }))
    to('ack', m.id)
    if (m.op !== 'available') open.add(m.id)
    // Only the page in front asks, as with the browser's own prompt.
    const answer = m.op === 'available' || document.hasFocus() ? send({ op: m.op, data: m.data, id: m.id, used: navigator.userActivation?.hasBeenActive ?? false, active: navigator.userActivation?.isActive ?? false }) : Promise.resolve(null)
    answer.then(async (a) => {
      // The browser's own prompt is next, and it answers only a page in front: Plaintext's window may still be closing.
      if (!a && m.op !== 'available') await front()
      open.delete(m.id)
      to('answer', m.id, a)
    })
  })
})()

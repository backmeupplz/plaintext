// Carries passkeys.js's requests from the page's world to the background,
// which asks the Plaintext app, and the answer back (DESIGN "Passkeys in the
// browser"). Registered only while paired with the Linux app, top frames only,
// from the start of the page. Nothing here is secret: the page made the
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

  // Asked and not yet answered: the page leaving (reload, navigation, close) gives up on them.
  const open = new Set()
  addEventListener('pagehide', () => open.forEach((id) => send({ op: 'cancel', id })))

  addEventListener('message', (e) => {
    const m = e.data
    if (e.source !== window || typeof m?.id !== 'string') return
    if (m[TAG] === 'abort') return void send({ op: 'cancel', id: m.id })
    if (m[TAG] !== 'ask') return
    to('ack', m.id)
    if (m.op !== 'available') open.add(m.id)
    // Only the page in front asks, as with the browser's own prompt.
    const answer = m.op === 'available' || document.hasFocus() ? send({ op: m.op, data: m.data, id: m.id }) : Promise.resolve(null)
    answer.then((a) => {
      open.delete(m.id)
      to('answer', m.id, a)
    })
  })
})()

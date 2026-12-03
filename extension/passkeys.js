// Runs in the page's own world (top frames only, registered only while paired
// with the Linux app), before the page's scripts, and wraps
// navigator.credentials so the Plaintext app on this computer can answer
// passkey sign-ins and new passkeys (DESIGN "Passkeys in the browser"). It
// only carries the request to passkeys-relay.js and builds the credential from
// the app's answer: the keys stay in the app, which also checks the site
// against the page's real address. Whenever the app doesn't answer (it's
// locked or has no passkey here, say), the browser's own prompt does, as if
// this weren't here.
;(() => {
  const creds = navigator.credentials
  const MARK = Symbol.for('plaintext.passkeys')
  // Once per page (Firefox may inject again after an update), and never in a sandboxed page, whose origin is opaque.
  if (!creds || !window.PublicKeyCredential || creds[MARK] || window.origin !== location.origin) return
  Object.defineProperty(creds, MARK, { value: true })
  const { get, create } = creds
  const TAG = 'plaintext-passkey'
  let next = 0

  function ask(op, data, signal) {
    return new Promise((resolve, reject) => {
      const stopped = () => signal.reason ?? new DOMException('The operation was aborted.', 'AbortError')
      if (signal?.aborted) return reject(stopped())
      const id = `${Date.now()}-${++next}`
      // Nobody there (the extension was turned off or updated since the page loaded): the browser answers.
      const alone = setTimeout(() => {
        done()
        // In case it's only slow: it mustn't ask the app too.
        postMessage({ [TAG]: 'abort', id }, location.origin)
        resolve(null)
      }, 1000)
      const done = () => {
        clearTimeout(alone)
        removeEventListener('message', heard)
        signal?.removeEventListener('abort', aborted)
      }
      const heard = (e) => {
        if (e.source !== window || e.data?.id !== id) return
        if (e.data[TAG] === 'ack') clearTimeout(alone)
        if (e.data[TAG] !== 'answer') return
        done()
        resolve(e.data.answer ?? null)
      }
      const aborted = () => {
        done()
        postMessage({ [TAG]: 'abort', id }, location.origin)
        reject(stopped())
      }
      addEventListener('message', heard)
      signal?.addEventListener('abort', aborted)
      postMessage({ [TAG]: 'ask', id, op, data }, location.origin)
    })
  }

  const bytes = (b) => new Uint8Array(ArrayBuffer.isView(b) ? b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength) : b)
  const b64 = (b) => btoa(String.fromCharCode(...bytes(b))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
  const buf = (s) => Uint8Array.from(atob(s.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0)).buffer

  /** What the app needs, or null for a call it doesn't take (no publicKey, or a mediation it doesn't offer). */
  function request(op, options) {
    const pk = options?.publicKey
    if (!pk || ['conditional', 'silent'].includes(options.mediation)) return null
    if (op === 'get') return { rpId: pk.rpId ?? '', challenge: b64(pk.challenge), allow: (pk.allowCredentials ?? []).map((c) => b64(c.id)) }
    return {
      rp: { id: pk.rp?.id ?? '', name: String(pk.rp?.name ?? '') },
      user: { id: b64(pk.user.id), name: String(pk.user.name ?? ''), displayName: String(pk.user.displayName ?? '') },
      challenge: b64(pk.challenge),
      // None listed means ES256 or RS256.
      algs: pk.pubKeyCredParams?.length ? pk.pubKeyCredParams.map((p) => p.alg) : [-7, -257],
      attachment: pk.authenticatorSelection?.authenticatorAttachment ?? null,
      exclude: (pk.excludeCredentials ?? []).map((c) => b64(c.id)),
    }
  }

  /** An object that reads like the browser's own: own values in front of its prototype's getters. */
  function made(proto, values) {
    const o = Object.create(proto)
    for (const [k, v] of Object.entries(values)) Object.defineProperty(o, k, { value: v, enumerable: true })
    return o
  }

  function credential(op, c, pk) {
    const response =
      op === 'get'
        ? made(AuthenticatorAssertionResponse.prototype, {
            clientDataJSON: buf(c.clientDataJSON),
            authenticatorData: buf(c.authenticatorData),
            signature: buf(c.signature),
            userHandle: c.userHandle ? buf(c.userHandle) : null,
          })
        : made(AuthenticatorAttestationResponse.prototype, {
            clientDataJSON: buf(c.clientDataJSON),
            attestationObject: buf(c.attestationObject),
            getTransports: () => [...c.transports],
            getAuthenticatorData: () => buf(c.authenticatorData),
            getPublicKey: () => buf(c.publicKey),
            getPublicKeyAlgorithm: () => c.publicKeyAlgorithm,
          })
    // Plaintext's passkeys are always discoverable.
    const extensions = () => (op === 'create' && pk.extensions?.credProps ? { credProps: { rk: true } } : {})
    const { credentialId, ...json } = c
    return made(PublicKeyCredential.prototype, {
      id: credentialId,
      rawId: buf(credentialId),
      type: 'public-key',
      authenticatorAttachment: 'platform',
      response,
      getClientExtensionResults: extensions,
      toJSON: () => ({ id: credentialId, rawId: credentialId, type: 'public-key', authenticatorAttachment: 'platform', response: { ...json }, clientExtensionResults: extensions() }),
    })
  }

  function wrap(op, original) {
    return function (options) {
      let data
      try {
        data = request(op, options)
      } catch {
        data = null // Malformed: the browser says how.
      }
      if (!data) return original.call(this, options)
      return ask(op, data, options.signal).then((a) => {
        if (a?.credential) return credential(op, a.credential, options.publicKey)
        if (a?.error) throw new DOMException(a.message ?? 'The operation either timed out or was not allowed.', a.error)
        return original.call(this, options)
      })
    }
  }

  creds.get = wrap('get', get)
  creds.create = wrap('create', create)

  // A browser on Linux may have no platform authenticator (Firefox there has none), so sites wouldn't offer
  // passkeys; the app is one while it's unlocked.
  const app = () => ask('available', null).then((yes) => yes === true, () => false)
  const uvpa = PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable
  if (uvpa) {
    PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable = function () {
      return uvpa.call(this).then((yes) => yes || app())
    }
  }
  const capabilities = PublicKeyCredential.getClientCapabilities
  if (capabilities) {
    PublicKeyCredential.getClientCapabilities = function () {
      return Promise.all([capabilities.call(this), app()]).then(([c, yes]) => (yes ? { ...c, userVerifyingPlatformAuthenticator: true, passkeyPlatformAuthenticator: true } : c))
    }
  }
})()

// The PRF spike for #1015. withPin(rpId) makes a non-discoverable security-key
// credential with the PIN required, then reads its PRF output twice with the
// same salt (should match) and once with another (should differ). withoutPin
// then asks with the PIN only discouraged (CTAP 2.1 keys give another output
// without it, CTAP 2.0 keys the same) and, as a control, without PRF.
const enc = new TextEncoder()
const hex = (b) => Array.from(new Uint8Array(b), (x) => x.toString(16).padStart(2, '0')).join('')
const salt = (s) => crypto.subtle.digest('SHA-256', enc.encode(`plaintext/spike/${s}`))
const rnd = (n) => crypto.getRandomValues(new Uint8Array(n))
// authenticatorData flags: UP 0x01, UV 0x04.
const flags = (ad) => { const f = new Uint8Array(ad)[32]; return { up: !!(f & 1), uv: !!(f & 4) } }
const err = (e) => `${e.name}: ${e.message}`

async function make(rpId) {
  const c = await navigator.credentials.create({ publicKey: {
    rp: { name: 'Plaintext PRF spike', ...(rpId && { id: rpId }) },
    user: { id: rnd(16), name: 'spike', displayName: 'spike' },
    challenge: rnd(32),
    pubKeyCredParams: [{ type: 'public-key', alg: -7 }, { type: 'public-key', alg: -8 }],
    authenticatorSelection: { authenticatorAttachment: 'cross-platform', residentKey: 'discouraged', userVerification: 'required' },
    extensions: { prf: {} },
  } })
  return { id: c.rawId, prf: c.getClientExtensionResults().prf, ...flags(c.response.getAuthenticatorData()) }
}

async function prf(rpId, id, uv, label) {
  const a = await navigator.credentials.get({ publicKey: {
    challenge: rnd(32),
    ...(rpId && { rpId }),
    allowCredentials: [{ type: 'public-key', id }],
    userVerification: uv,
    ...(label && { extensions: { prf: { eval: { first: await salt(label) } } } }),
  } })
  const first = a.getClientExtensionResults().prf?.results?.first
  return { out: first ? hex(first) : null, ...flags(a.response.authenticatorData) }
}

/** The checks with the PIN, as a report. Automation calls withoutPin(report)
 *  separately, after telling the virtual key to stop verifying. */
async function withPin(rpId) {
  const r = { origin: location.origin, rpId: rpId || '(origin)', ua: navigator.userAgent }
  try {
    const c = await make(rpId)
    r.cred = hex(c.id)
    r.create = { prf: c.prf, up: c.up, uv: c.uv }
    const a = await prf(rpId, c.id, 'required', 'a')
    const a2 = await prf(rpId, c.id, 'required', 'a')
    const b = await prf(rpId, c.id, 'required', 'b')
    r.uv = { a, a2, b }
    r.verdict = { prfOutput: !!a.out, stable: !!a.out && a.out === a2.out, saltMatters: !!a.out && a.out !== b.out, uvFlag: a.uv && a2.uv && b.uv }
  } catch (e) {
    r.error = err(e)
  }
  return r
}

async function withoutPin(r) {
  if (r.error) return r
  const id = new Uint8Array(r.cred.match(/../g).map((x) => parseInt(x, 16)))
  try { r.noUv = await prf(r.rpId === '(origin)' ? '' : r.rpId, id, 'discouraged', 'a') } catch (e) { r.noUv = { error: err(e) } }
  // Control: the same request without PRF, to tell a browser that asks for the PIN because of PRF.
  try { r.noUvNoPrf = await prf(r.rpId === '(origin)' ? '' : r.rpId, id, 'discouraged', null) } catch (e) { r.noUvNoPrf = { error: err(e) } }
  r.verdict.noUvFlag = r.noUv.uv === false
  r.verdict.noUvDiffers = r.noUv.out ? r.noUv.out !== r.uv.a.out : null
  return r
}

document.getElementById('go').onclick = async () => {
  const out = document.getElementById('out')
  out.textContent = 'Follow your browser’s prompts…'
  try {
    out.textContent = JSON.stringify(await withoutPin(await withPin(document.getElementById('rp').value.trim())), null, 2)
  } catch (e) {
    out.textContent = err(e)
  }
}

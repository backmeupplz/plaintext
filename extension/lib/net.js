// The only way Plaintext's core (Rust, compiled to WebAssembly) reaches a
// server. It hands over a request and gets [status, bytes] back; every key,
// seal and check stays in Rust.
const LIMIT = 128 << 20 // as the CLI's response cap
const TIMEOUT = 120_000
const FILE_TIMEOUT = 600_000 // an attachment (up to 64 MB) on a slow line: the CLI's overall limit

/** A signal that aborts with either one (Safari before 17.4 has no `AbortSignal.any`). */
function either(a, b) {
  if (AbortSignal.any) return AbortSignal.any([a, b])
  const c = new AbortController()
  for (const s of [a, b]) if (s.aborted) return s // its abort event has been and gone
  a.addEventListener('abort', () => c.abort(a.reason), { once: true })
  // On `b` only until `a` (the request's timeout) fires, so a long-lived `b` doesn't gather one per request.
  b.addEventListener('abort', () => c.abort(b.reason), { once: true, signal: a })
  return c.signal
}

/** `cancel` (an AbortSignal) can stop an attachment's request (`/v1/vaults/{id}/files/{id}`), which may run
 *  for minutes; nothing else, since a request that went out may still have changed the server. */
export async function send(method, url, token, body, cancel) {
  const file = /\/files\/[0-9a-f]+$/.test(new URL(url).pathname)
  const timeout = AbortSignal.timeout(file ? FILE_TIMEOUT : TIMEOUT)
  const headers = { 'content-type': 'application/json' }
  if (token) headers.authorization = `Bearer ${token}`
  const res = await fetch(url, {
    method,
    headers,
    body,
    // A server can't bounce a request (and its token) to another host.
    redirect: 'error',
    credentials: 'omit',
    cache: 'no-store',
    referrerPolicy: 'no-referrer',
    signal: file && cancel ? either(timeout, cancel) : timeout,
  })
  const parts = []
  let size = 0
  const reader = res.body?.getReader()
  while (reader) {
    const { done, value } = await reader.read()
    if (done) break
    size += value.length
    if (size > LIMIT) {
      reader.cancel()
      throw new Error('the server sent more than any vault holds')
    }
    parts.push(value)
  }
  const out = new Uint8Array(size)
  let at = 0
  for (const p of parts) {
    out.set(p, at)
    at += p.length
  }
  return [res.status, out]
}

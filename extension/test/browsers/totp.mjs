// The demo login's one-time codes (RFC 6238, SHA-1, 6 digits), worked out here
// rather than by Plaintext: the one for now and the one before, in case the
// step turned between filling and checking.
import { createHmac } from 'node:crypto'

const SECRET = 'JBSWY3DPEHPK3PXP'
const key = Buffer.from(SECRET.replace(/=+$/, '').split('').map((c) => 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567'.indexOf(c).toString(2).padStart(5, '0')).join('').match(/.{8}/g).map((b) => parseInt(b, 2)))

function at(step) {
  const msg = Buffer.alloc(8)
  msg.writeBigUInt64BE(BigInt(step))
  const h = createHmac('sha1', key).update(msg).digest()
  const o = h[19] & 15
  return String((h.readUInt32BE(o) & 0x7fffffff) % 1_000_000).padStart(6, '0')
}

export const codes = () => {
  const step = Math.floor(Date.now() / 30_000)
  return [at(step), at(step - 1)]
}
export const totpSecret = SECRET

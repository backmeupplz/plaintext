// Stand-ins for the payment providers' card frames (lib/fields.js PAYS), which are https at the providers' own names: a
// proxy whose every CONNECT ends at a TLS server here, with a certificate made on the spot. The browser is started with it
// as its https proxy, and told to take the certificate. The frames, by path: /number, /expiry, /cvc and /name have a box
// each, as Shopify's, Adyen's and Braintree's do, and /all a whole card, as Stripe's; ?dark for white text on nothing.
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import http from 'node:http'
import https from 'node:https'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const box = { number: '<input name=number autocomplete=cc-number inputmode=numeric placeholder="1234 1234 1234 1234">', expiry: '<input name=expiry autocomplete=cc-exp placeholder="MM / YY">', cvc: '<input name=cvc type=password autocomplete=cc-csc maxlength=4>', name: '<input name=name autocomplete=cc-name>' }
const frame = (path, dark) => `<!doctype html><style>body{margin:0}input{display:block;box-sizing:border-box;width:100%;height:40px;font:16px system-ui;border:1px solid #999;${dark ? 'color:#fff;background:transparent' : ''}}</style>
<form>${path === '/all' ? box.number + box.expiry + box.cvc : (box[path.slice(1)] ?? '')}</form>`

export async function providers() {
  const dir = mkdtempSync(join(tmpdir(), 'pt-providers-'))
  execFileSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', '-subj', '/CN=providers', '-keyout', join(dir, 'k'), '-out', join(dir, 'c')], { stdio: 'ignore' })
  const site = https.createServer({ key: readFileSync(join(dir, 'k')), cert: readFileSync(join(dir, 'c')) }, (req, res) => {
    const u = new URL(req.url, 'https://x')
    res.writeHead(200, { 'content-type': 'text/html' })
    res.end(frame(u.pathname, u.searchParams.has('dark')))
  })
  rmSync(dir, { recursive: true, force: true })
  const proxy = http.createServer((req, res) => res.writeHead(502).end())
  proxy.on('connect', (req, socket, head) => {
    socket.on('error', () => {})
    socket.write('HTTP/1.1 200 OK\r\n\r\n')
    if (head.length) socket.unshift(head)
    site.emit('connection', socket)
  })
  await new Promise((r) => proxy.listen(0, '127.0.0.1', r))
  proxy.unref()
  return proxy.address().port
}

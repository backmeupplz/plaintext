// Stand-ins for the payment providers' card frames (lib/fields.js PAYS), which are https at the providers' own names: a
// proxy whose every CONNECT ends at a TLS server here, with a certificate made on the spot. The browser is started with it
// as its https proxy, and told to take the certificate. The frames, by path: /number, /expiry, /cvc and /name have a box
// each, as Shopify's, Adyen's and Braintree's do, and /all a whole card, as Stripe's; ?dark for white text on nothing.
// /address is Stripe's address form: the rest of it shows a moment after the street has something in it.
// And Proton's: a page at any host whose form is in a frame of <its name>-api.<its site>, which holds Chargebee's frames,
// a box each, over a button of its own; /faded has a second such frame that can't be seen.
// Plex's sign-in, as companies frame one from another of their addresses (fields.js LOGINS): /sign-in at any host frames
// app.plex.tv's /auth-form, which says what was sent.
// /paypage is Barclaycard's payment page, by its style guide's ids, as HMRC frames it: labels and menus, nothing marked.
// /consent, at any host, is like Google's consent page: a link whose words are the query's, to a help page in a new tab.
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import http from 'node:http'
import https from 'node:https'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const box = { number: '<input name=number autocomplete=cc-number inputmode=numeric placeholder="1234 1234 1234 1234">', expiry: '<input name=expiry autocomplete=cc-exp placeholder="MM / YY">', cvc: '<input name=cvc type=password autocomplete=cc-csc maxlength=4>', name: '<input name=name autocomplete=cc-name>' }
const frame = (path, dark) => `<!doctype html><style>body{margin:0}input{display:block;box-sizing:border-box;width:100%;height:40px;font:16px system-ui;border:1px solid #999;${dark ? 'color:#fff;background:transparent' : ''}}</style>
<form>${path === '/all' ? box.number + box.expiry + box.cvc : (box[path.slice(1)] ?? '')}</form>`

const address = `<!doctype html><style>body{margin:0}label,input,select{display:block;box-sizing:border-box;width:100%;font:16px system-ui}input,select{height:32px}</style>
<form><label>Full name<input name=name autocomplete="billing name"></label><label>Country<select name=country autocomplete="billing country"><option value=CA selected>Canada</option><option value=DE>Germany</option></select></label>
<label>Address<input name=line1 autocomplete="billing address-line1"></label><div id=rest hidden><label>City<input name=city autocomplete="billing address-level2"></label><label>Postal code<input name=postal autocomplete="billing postal-code"></label></div></form>
<script>document.querySelector('[name=line1]').addEventListener('input', () => setTimeout(() => (rest.hidden = false), 400))</script>`

const menu = (id, first, all) => `<select id=${id} name=${id}><option value="">${first}</option>${all.map((x) => `<option value="${x}">${x}</option>`).join('')}</select>`
const paypage = `<!doctype html><style>body{margin:16px;font:16px system-ui}label,input{display:block}input{width:250px;height:24px;margin:0 0 16px}</style><h2>Card details</h2><form id=cardEntryForm autocomplete=off>
<label for=cardholderName>Name on card</label><input id=cardholderName name=cardholderName autocomplete=off><label for=cardNumber>Card number</label><input id=cardNumber name=cardNumber autocomplete=off maxlength=23>
<label for=expiryMonth>Expiry date</label>${menu('expiryMonth', 'Month', Array.from({ length: 12 }, (_, i) => String(i + 1).padStart(2, '0')))}${menu('expiryYear', 'Year', Array.from({ length: 12 }, (_, i) => String(2026 + i)))}
<label for=csc>Card security code</label><input id=csc name=csc type=password autocomplete=off maxlength=4><button type=button>Continue</button></form>`

const inner = (name) => `<iframe id=${name} src="https://js.chargebee.com/${name}" style="border:0;display:block;margin:0 0 8px;width:300px;height:40px"></iframe>`
const around = `<!doctype html><style>body{margin:0;padding:6px}</style>${['number', 'expiry', 'cvc'].map(inner).join('')}<button type=button>Card help</button>`
const outer = (host, faded) => {
  const src = `https://${host.replace(/^(\w+)\./, "$1-api.")}/form`
  return `<!doctype html><title>Pay</title><h1>Pay</h1>${faded ? `<iframe src="${src}?2" style="opacity:0.05" width=400 height=190></iframe>` : ''}<iframe id=form src="${src}" width=400 height=190 style="border:2px solid #ccc;margin-left:50px"></iframe><label>Name on card<input name=holder></label>`
}

export async function providers() {
  const dir = mkdtempSync(join(tmpdir(), 'pt-providers-'))
  execFileSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', '-subj', '/CN=providers', '-keyout', join(dir, 'k'), '-out', join(dir, 'c')], { stdio: 'ignore' })
  const site = https.createServer({ key: readFileSync(join(dir, 'k')), cert: readFileSync(join(dir, 'c')) }, (req, res) => {
    const u = new URL(req.url, 'https://x')
    res.writeHead(200, { 'content-type': 'text/html' })
    if (['/pay', '/faded'].includes(u.pathname)) return res.end(outer(req.headers.host, u.pathname === '/faded'))
    if (u.pathname === '/sign-in') return res.end('<!doctype html><title>Plex</title><iframe src="https://app.plex.tv/auth-form" width=520 height=560 style="border:0"></iframe>')
    if (u.pathname === '/auth-form' && req.method === 'POST') {
      let body = ''
      req.on('data', (c) => (body += c))
      return req.on('end', () => {
        const q = new URLSearchParams(body)
        res.end(`<!doctype html><p id=got>${q.get('password') === 'hunter2-demo' ? 'signed in' : 'wrong'}: ${q.get('email')}</p>`)
      })
    }
    if (u.pathname === '/auth-form') return res.end('<!doctype html><title>Plex</title><form method=post><label>Email or Username<input name=email type=email autocomplete="username email"></label><br><label>Password<input name=password type=password autocomplete=current-password></label><br><button type=submit>Sign In</button></form>')
    if (u.pathname === '/paypage') return res.end(paypage)
    if (u.pathname === '/address') return res.end(address)
    // The same in a frame of the page's own, under its heading.
    if (u.pathname === '/consent' && u.searchParams.get('in')) return res.end(`<!doctype html><title>Shop</title><h1>${u.searchParams.get('in').replace('&', '&amp;')}</h1><iframe src="/consent?says=${encodeURIComponent(u.searchParams.get('says'))}" width=460 height=300></iframe>`)
    if (u.pathname === '/consent') return res.end(`<!doctype html><title>${u.searchParams.get('title') ?? 'Sign in'}</title><h1>You’re signing back in</h1><p><a target=_blank href="/help">${u.searchParams.get('says')}</a></p><button>Cancel</button><button>Continue</button>${u.searchParams.get('out') ? '<button hidden>Log out</button>' : ''}<h2 hidden>Cookie settings</h2>`)
    res.end(u.pathname === '/form' ? around : frame(u.pathname, u.searchParams.has('dark')))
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

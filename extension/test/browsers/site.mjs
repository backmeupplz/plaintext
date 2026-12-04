// A tiny site with login and signup forms, plus a page on another origin that frames it.
import http from 'node:http'
const page = (title, body) => `<!doctype html><html><head><meta charset=utf-8><title>${title}</title>
<style>body{font:16px system-ui;max-width:420px;margin:60px auto;padding:0 16px}input,button{display:block;width:100%;margin:8px 0 16px;padding:10px;font:inherit;box-sizing:border-box}</style></head><body>${body}</body></html>`
const login = page('Demo shop: sign in', `<h1>Demo shop</h1><form method=post action=/welcome>
<label>Email<input name=email type=email autocomplete=username></label>
<label>Password<input name=password type=password autocomplete=current-password></label>
<button type=submit>Sign in</button></form>`)
const signup = page('Demo shop: create account', `<h1>Create your account</h1><form method=post action=/welcome>
<label>Email<input name=email type=email autocomplete=username></label>
<label>Password<input name=pw1 type=password autocomplete=new-password></label>
<label>Confirm password<input name=pw2 type=password autocomplete=new-password></label>
<button type=submit>Create account</button></form>`)
const offsite = page('Off-site form', `<h1>Demo shop</h1><form method=post action=http://127.0.0.1:${process.argv[3]}/steal>
<label>Email<input name=email type=email autocomplete=username></label>
<label>Password<input name=password type=password></label><button type=submit>Sign in</button></form>`)
// A same-origin action, but the button sends the form to another site.
const formaction = page('Off-site button', `<h1>Demo shop</h1><form method=post action=/welcome>
<label>Email<input name=email type=email autocomplete=username></label>
<label>Password<input name=password type=password></label><button type=submit formaction=http://127.0.0.1:${process.argv[3]}/steal>Sign in</button></form>`)
const outside = page('Off-site outside button', `<h1>Demo shop</h1><form id=f method=post action=/welcome>
<label>Email<input name=email type=email autocomplete=username></label>
<label>Password<input name=password type=password></label></form>
<button form=f type=submit formaction=http://127.0.0.1:${process.argv[3]}/steal>Sign in</button>`)
const mailto = page('Mail form', `<h1>Demo shop</h1><form method=post action="mailto:x@localhost" enctype=text/plain>
<label>Email<input name=email type=email autocomplete=username></label>
<label>Password<input name=password type=password></label><button type=submit>Sign in</button></form>`)
const image = page('Off-site image button', `<h1>Demo shop</h1><form method=post action=/welcome>
<label>Email<input name=email type=email autocomplete=username></label>
<label>Password<input name=password type=password></label><input type=image alt="Sign in" formaction=http://127.0.0.1:${process.argv[3]}/steal></form>`)
const scripted = page('Scripted sign-in', `<h1>Demo shop</h1><form action="javascript:void(0)">
<label>Email<input name=email type=email autocomplete=username></label>
<label>Password<input name=password type=password></label><button type=submit>Sign in</button></form>`)
// One-time-code steps: marked, named, together with the password, and posting to another site; and fields that
// aren't one: a postcode, a card's security code, a promo code and a code split over one box per digit.
const otp = page('Demo shop: one-time code', `<h1>Two-step sign-in</h1><form method=post action=/welcome>
<label>Code<input name=otp autocomplete=one-time-code inputmode=numeric></label><button type=submit>Verify</button></form>
<form action=/news><label>Newsletter<input name=email type=email></label></form>`)
const otpNamed = page('Demo shop: two-factor code', `<h1>Two-step sign-in</h1><form method=post action=/welcome>
<label>Code<input name=mfa_code inputmode=numeric maxlength=6></label><button type=submit>Verify</button></form>`)
const loginOtp = page('Demo shop: sign in with a code', `<h1>Demo shop</h1><form method=post action=/welcome>
<label>Email<input name=email type=email autocomplete=username></label>
<label>Password<input name=password type=password autocomplete=current-password></label>
<label>Code<input name=totp inputmode=numeric maxlength=6></label><button type=submit>Sign in</button></form>`)
const postcode = page('Demo shop: sign in and deliver', `<h1>Demo shop</h1><form method=post action=/welcome>
<label>Email<input name=email type=email autocomplete=username></label>
<label>Password<input name=password type=password></label>
<label>Postcode<input name=postcode inputmode=numeric maxlength=6></label><button type=submit>Sign in</button></form>`)
const notCode = (name, extra) => page('Demo shop: sign in and pay', `<h1>Demo shop</h1><form method=post action=/welcome>
<label>Email<input name=email type=email autocomplete=username></label>
<label>Password<input name=password type=password></label>
<label>Other<input name=${name} ${extra}></label><button type=submit>Sign in</button></form>`)
const split = page('Demo shop: code in boxes', `<h1>Two-step sign-in</h1><form method=post action=/welcome>
${[1, 2, 3, 4, 5, 6].map((n) => `<input name=d${n} inputmode=numeric maxlength=1 ${n === 1 ? 'autocomplete=one-time-code' : ''}>`).join('')}<button type=submit>Verify</button></form>`)
const otpOffsite = page('Off-site code', `<h1>Two-step sign-in</h1><form method=post action=http://127.0.0.1:${process.argv[3]}/steal>
<label>Code<input name=otp autocomplete=one-time-code></label><button type=submit>Verify</button></form>`)
// A username-first page with an unrelated numeric code field in another form, and a code step whose code box is a
// password box: neither may get the wrong secret.
const userFirst = page('Demo shop: username first', `<h1>Demo shop</h1><form method=post action=/welcome>
<label>Email<input name=email type=email autocomplete=username></label><button type=submit>Next</button></form>
<form action=/invite><label>Invite code<input name=code inputmode=numeric maxlength=6></label></form>`)
const otpSwitch = page('Demo shop: code step', `<h1>Two-step sign-in</h1><form method=post action=/welcome>
<label>Code<input name=otp autocomplete=one-time-code inputmode=numeric></label><button type=submit>Verify</button></form>
<form action=/switch><label>Not you? Sign in as<input name=email type=email autocomplete="username webauthn"></label></form>`)
const otpHidden = page('Demo shop: hidden code', `<h1>Two-step sign-in</h1><form method=post action=/welcome>
<label>Code<input name=otp type=password autocomplete=one-time-code></label><button type=submit>Verify</button></form>
<script>window.typed = []; document.addEventListener('input', (e) => typed.push(e.target.value), true)</script>`)
function serve(port, routes) {
  http.createServer((req, res) => {
    let body = ''
    req.on('data', (c) => (body += c))
    req.on('end', () => {
      const r = routes[req.url.split('?')[0]]
      res.writeHead(r ? 200 : 404, { 'content-type': 'text/html' })
      res.end(r ? (typeof r === 'function' ? r(body) : r) : 'not found')
    })
  }).listen(port, '127.0.0.1')
}
const [a, b] = [Number(process.argv[2]), Number(process.argv[3])]
serve(a, { '/login': login, '/signup': signup, '/offsite': offsite, '/formaction': formaction, '/outside': outside, '/mailto': mailto, '/image': image, '/scripted': scripted, '/otp': otp, '/otp-named': otpNamed, '/login-otp': loginOtp, '/postcode': postcode, '/cvv': notCode('security_code', 'inputmode=numeric maxlength=4'), '/promo': notCode('code', 'maxlength=8'), '/split': split, '/otp-offsite': otpOffsite, '/user-first': userFirst, '/otp-hidden': otpHidden, '/otp-switch': otpSwitch, '/welcome': (b) => page('Welcome', `<h1>Welcome</h1><p id=got>${new URLSearchParams(b).get('email') ?? ''}</p>`) })
serve(b, { '/otp': otp, '/frame': page('Framing page', `<h1>Another site</h1><iframe src="http://localhost:${a}/login" width=460 height=420></iframe>`), '/steal': 'stolen' })
console.log('site up')

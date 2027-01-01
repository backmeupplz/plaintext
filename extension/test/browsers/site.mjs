// A tiny site with login and signup forms, plus a page on another origin that frames it.
import http from 'node:http'
const page = (title, body) => `<!doctype html><html><head><meta charset=utf-8><title>${title}</title>
<style>body{font:16px system-ui;max-width:420px;margin:60px auto;padding:0 16px}input,button{display:block;width:100%;margin:8px 0 16px;padding:10px;font:inherit;box-sizing:border-box}[hidden]{display:none}</style></head><body>${body}</body></html>`
const login = page('Demo shop: sign in', `<h1>Demo shop</h1><form method=post action=/welcome>
<label>Email<input name=email type=email autocomplete=username></label>
<label>Password<input name=password type=password autocomplete=current-password></label>
<button type=submit>Sign in</button></form>`)
// A password field with the page's own show-password button drawn over its right end, as LinkedIn's.
const eye = page('Demo shop: sign in', `<h1>Demo shop</h1><form method=post action=/welcome>
<label>Email<input name=email type=email autocomplete=username></label>
<label>Password<span style="position:relative;display:block"><input name=password type=password autocomplete=current-password style="padding-right:64px">
<button type=button id=eye style="position:absolute;right:8px;top:8px;width:48px;margin:0;padding:10px 0;background:#ddd;border:0">Show</button></span></label>
<button type=submit>Sign in</button></form>`)
const signup = page('Demo shop: create account', `<h1>Create your account</h1><form method=post action=/welcome>
<label>Email<input name=email type=email autocomplete=username></label>
<label>Password<input name=pw1 type=password autocomplete=new-password></label>
<label>Confirm password<input name=pw2 type=password autocomplete=new-password></label>
<button type=submit>Create account</button></form>`)
// Its username first, under a header with a login form of its own and over a newsletter.
const signupFirst = page('Demo shop: join, step 1', `<form action=/welcome><input name=email type=email autocomplete=username><input name=password type=password></form>
<h1>Join</h1><form method=post action=/welcome><label>Pick a username<input name=username></label><button type=submit>Next</button></form>
<form action=/news><label>Newsletter<input name=news type=email autocomplete=email></label></form>`)
// One that asks for a name, a username and an email address.
const signupUser = page('Demo shop: join', `<h1>Join</h1><form method=post action=/welcome>
<label>First name<input name=first id=user_first_name></label>
<label>Username<input name=username></label>
<label>Email<input name=email type=email></label>
<label>Password<input name=pw1 type=password autocomplete=new-password></label>
<button type=submit>Join</button></form>`)
// Rails' names, where each field says `user`; and one in no form, under a header's login in none either.
const signupRails = page('Demo shop: join', `<h1>Join</h1><form method=post action=/welcome>
<label>Email<input name=user[email] id=user_email type=email></label>
<label>Username<input name=user[username] id=user_username autocomplete=username></label>
<label>Company<input name=user[company] id=user_company></label>
<label>Name<input name=user[name] id=user_name autocomplete=name></label>
<label>Last name<input name=user[last_name] id=user_last_name></label>
<label>Password<input name=pw1 type=password autocomplete=new-password></label>
<button type=submit>Join</button></form>`)
// Its username field says nothing but `user[username]`, right above the company's; and one that asks for no username.
const signupPlain = page('Demo shop: join', `<h1>Join</h1><form method=post action=/welcome>
<label>Email<input name=user[email] id=user_email type=email></label>
<label>Username<input name=user[username] id=user_username></label>
<label>Company<input name=user[company] id=user_company></label>
<label>Password<input name=pw1 type=password autocomplete=new-password></label>
<button type=submit>Join</button></form>`)
const signupEmail = page('Demo shop: join', `<h1>Join</h1><form method=post action=/welcome>
<label>Name<input name=user[name] id=user_name></label>
<label>Email<input name=user[email] id=user_email type=email></label>
<label>Password<input name=pw1 type=password autocomplete=new-password></label>
<button type=submit>Join</button></form>`)
// The address twice, and the username after the password.
const signupAfter = page('Demo shop: join', `<h1>Join</h1><form method=post action=/welcome>
<label>Email<input name=email type=email></label>
<label>Email again<input name=confirm_email type=email></label>
<label>Password<input name=pw1 type=password autocomplete=new-password></label>
<label>Username<input name=user[login] id=user_login></label>
<button type=submit>Join</button></form>`)
const signupBare = page('Demo shop: join', `<input name=login id=header-login><input name=old type=password>
<h1>Join</h1><label>Username<input name=username></label><label>Email<input name=email type=email></label>
<label>Password<input name=pw1 type=password autocomplete=new-password></label><button type=button>Join</button>`)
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
// aren't one: a postcode, a card's security code, and a promo code. And a code over six boxes.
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
${[1, 2, 3, 4, 5, 6].map((n) => `<input name=d${n} style="display:inline-block;width:44px" inputmode=numeric maxlength=1 ${n === 1 ? 'autocomplete=one-time-code' : ''}>`).join('')}<button type=submit>Verify</button></form>`)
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
// Frames: the login framed by a page of its own site, and the same in a sandboxed frame (an opaque origin).
const framed = page('Demo shop: framed sign-in', `<h1>Demo shop</h1><iframe src="/login" width=460 height=420></iframe>`)
const framedSandbox = page('Demo shop: sandboxed frame', `<h1>Demo shop</h1><iframe sandbox="allow-forms allow-scripts" src="/login" width=460 height=420></iframe>`)
// With no room for a list under its field, with a login in the page too, a frame deeper, one waiting for a passkey, and one
// whose way up goes through another site's page.
const framedShort = page('Demo shop: a short frame', `<h1>Demo shop</h1><iframe id=in src="/login" width=460 height=390 style="border:7px solid #ccc"></iframe><p style="height:1200px">Below</p>`)
const framedBoth = login.replace('</form>', '</form><iframe src="/login" width=400 height=390></iframe>')
const framedDeep = page('Demo shop: a frame in a frame', `<h1>Demo shop</h1><iframe src="/framed-short" width=520 height=560></iframe>`)
const framedKey = page('Demo shop: a passkey in a frame', `<h1>Demo shop</h1><iframe src="/key" width=460 height=420></iframe>`)
const framedThrough = page('Demo shop: a frame in another site', `<h1>Demo shop</h1><iframe src="http://127.0.0.1:${process.argv[3]}/frame-allowed" width=500 height=560 allow="publickey-credentials-get *; publickey-credentials-create *"></iframe>`)
// One a page keeps ready out of sight, and shows with a button.
const framedLater = page('Demo shop: a sign-in it opens', `<h1>Demo shop</h1><button id=open onclick="box.hidden = !box.hidden">Log in</button><div id=box hidden><iframe id=in src="/login" width=460 height=390></iframe></div>`)
const framedElsewhere = page('Demo shop: sign-in framed from another origin', `<h1>Demo shop</h1><iframe src="http://127.0.0.1:${process.argv[3]}/login" width=460 height=420></iframe>`)
// Checkout (covers first, compact, as they're checked only in the window): an identity's fields by autocomplete, a card's by name, and fields a page could hide to collect more than
// the person sees going in (transparent, off the page, zero-sized, display:none, filtered, with see-through text,
// under its own label, even over just the most of it, masked, even by a fading edge, or past the side of a page that can't scroll sideways), next to
// a visible phone field, one under a see-through floating label and one under a small opaque one, which fill.
const cardFields = `<label>Card number<input name=cardnumber inputmode=numeric></label>
<label>Expiry month<select name=exp_month><option value="">Month</option>${Array.from({ length: 12 }, (_, i) => `<option value=${i + 1}>${String(i + 1).padStart(2, '0')}</option>`).join('')}</select></label>
<label>Expiry year<select name=exp_year><option value="">Year</option>${[2027, 2028, 2029, 2030].map((y) => `<option>${y}</option>`).join('')}</select></label>
<label>CVC<input name=cvc maxlength=4></label>
<label>Card PIN<input name=cardpin inputmode=numeric maxlength=4></label>`
const checkout = page('Demo shop: checkout', `<style>html,body{height:100%}body{overflow-x:hidden}.cv input{margin:0 0 2px;padding:2px}</style><h1>Checkout</h1><form method=post action=/welcome>
<div class=cv><div style="height:0;overflow:hidden"><input name=phone5 autocomplete=tel></div>
<input name=phone6 autocomplete=tel style="clip-path:inset(50%)">
<div style="opacity:0.05"><input name=phone7 autocomplete=tel></div>
<div style="position:relative"><input name=phone8 autocomplete=tel style="position:relative;z-index:-1"><div style="position:absolute;inset:0;background:#fff"></div></div>
<div style="position:relative"><input id=p13 name=phone13 autocomplete=tel><label for=p13 style="position:absolute;inset:0;background:#fff">Phone</label></div>
<div style="position:relative"><input id=p17 name=phone17 autocomplete=tel><label for=p17 style="position:absolute;inset:0"><span style="display:block;height:100%;background:#fff">Phone</span></label></div>
<div style="position:relative"><input id=p18 name=phone18 autocomplete=tel><label for=p18 style="position:absolute;inset:0;background-image:linear-gradient(#fff,#fff)">Phone</label></div>
<label style="display:block;background:#fff"><input name=phone19 autocomplete=tel style="position:relative;z-index:-1"></label>
<div style="position:relative;width:240px"><input id=p21 name=phone21 autocomplete=tel style="width:230px"><label for=p21 style="position:absolute;left:0;top:0;bottom:2px;width:60%;background:#fff">Phone</label></div>
<div style="position:relative;width:240px"><input id=p20 name=wphone autocomplete="work tel" style="width:230px"><label for=p20 style="position:absolute;left:100px;top:0;bottom:2px;display:flex;align-items:center;background:#fff;padding:0 4px;font-size:10px">Work</label></div>
<div style="position:relative"><input id=p15 name=mobile autocomplete="mobile tel"><label for=p15 style="position:absolute;inset:0">Mobile</label></div></div>
<input name=phone9 autocomplete=tel style="position:absolute;top:20000px">
<input name=phone10 autocomplete=tel style="filter:opacity(0)">
<input name=phone11 autocomplete=tel style="mask-image:linear-gradient(transparent,transparent);-webkit-mask-image:linear-gradient(transparent,transparent)">
<input name=phone12 autocomplete=tel style="color:transparent;background:transparent;border:0">
<input name=phone15 autocomplete=tel style="-webkit-text-fill-color:transparent">
<input name=phone16 autocomplete=tel style="color:rgba(0,0,0,.02)">
<label>Phone<input name=tel autocomplete=tel></label>
<div style="mask-image:linear-gradient(black 90%,transparent);-webkit-mask-image:linear-gradient(black 90%,transparent)"><input name=phone20 autocomplete=tel></div>
<label>First name<input name=fn autocomplete="shipping given-name"></label>
<label>Last name<input name=ln autocomplete="shipping family-name"></label>
<label>Email<input name=em type=email autocomplete=email></label>
<label>Street<input name=street autocomplete="shipping address-line1"></label>
<label>City<input name=town autocomplete="shipping address-level2"></label>
<label>ZIP<input name=zip autocomplete="shipping postal-code"></label>
<label>Country<select name=country autocomplete="shipping country-name"><option value="">Choose</option><option value=FR>France</option><option value=DE>Germany</option></select></label>
<input name=phone autocomplete=tel style="opacity:0">
<input name=phone2 autocomplete=tel style="position:absolute;left:-9999px">
<input name=phone3 autocomplete=tel style="width:1px;height:1px;padding:0;border:0">
<input name=phone4 autocomplete=tel style="display:none">
${cardFields}
<button type=submit>Pay</button></form>
<input name=phone14 autocomplete=tel style="position:absolute;left:5000px;top:100px">`)
const cardOnly = page('Card fields', `<form>${cardFields}</form>`)
// A card with its billing address in the same form, one for shipping, which isn't the card's, and a box for an email.
const cardBilling = page('Demo shop: pay', `<style>label{display:inline-block;width:45%}input,select{margin:0 0 2px;padding:3px}</style><form>${cardFields}<label>First name<input name=fn autocomplete="billing given-name"></label><label>Last name<input name=ln></label>
<label>Address<input name=address1></label><label>Apartment<input name=address2></label><label>City<input name=city></label><label>State<select name=state><option value="">State</option><option value=IL>Illinois</option></select></label><label>ZIP<input name=zip></label>
<label>Country<select name=country><option value=US>United States</option><option value=DE>Germany</option></select></label>
<label>Street<input name=ship autocomplete="shipping address-line1"></label><label>Delivery city<input name=city2></label><label>Email<input name=em type=email></label></form>`)
// An address form drawn anew, empty, a moment after another country is chosen, with states only then, as Apple's checkout
// does (#1917), and may lose the card's number as well. A country told of again goes back to the shop's own.
const cardRedraw = page('Demo shop: pay', `<style>label{display:inline-block;width:45%}input,select{margin:0 0 2px;padding:3px}</style><form>${cardFields}
<label>Country<input name=country value=Canada></label><div id=a></div></form><script>
const draw = (states) => (a.innerHTML = '<label>Address<input name=address1></label><label>Apartment<input name=address2></label><label>City<input name=city></label><label>ZIP<input name=zip></label><label>State<select name=state><option value="">State</option>' + states + '</select></label>')
draw('')
const c = document.querySelector('[name=country]')
let was = c.value
c.onchange = () => { const same = c.value === was; was = c.value; setTimeout(() => { if (same) c.value = was = 'Canada'; draw(same ? '' : '<option value=IL>Illinois</option>'); document.querySelector('[name=cardnumber]').value = '' }, 1500) }
</script>`)
// A security code in a password box, as many shops have it, over a button that moves on.
const cardCode = page('Demo shop: pay', `<h1>Pay</h1><form method=post action=/welcome><label>Card number<input name=cardnumber></label>
<label>Expires<input name=exp placeholder="MM/YY"></label><label>CVC<input name=cvc type=password maxlength=4></label><button type=submit>Continue</button></form>`)
// Fields a person can't read beside ones they can: text of no size, scaled down, or the colour of what's behind it
// (in rgb, in oklch, which a canvas reads, and over a parent's background), and one further down, out of view. And a
// second form beside it with fields of its own (#1609).
const checkoutMore = page('Demo shop: more checkout', `<style>body{max-width:900px}input{margin:2px 0 6px;padding:4px}</style><button id=go style="width:auto;margin:0">Proceed</button><div style="display:flex;gap:24px;align-items:flex-start">
<form style="flex:1"><label>First name<input name=fn autocomplete=given-name></label><label>Last name<input name=ln autocomplete=family-name></label><label>Phone<input name=tel autocomplete=tel></label>
<div style="position:relative"><div style="position:absolute;inset:0;background:#123456"></div><input name=dark autocomplete=tel style="position:relative;color:#fff;background:transparent"></div>
<input name=p7 autocomplete=tel style="color:#fff;background-image:linear-gradient(#fff,#fff)">
<input name=p8 autocomplete=tel style="transform:scaleX(.05);transform-origin:0 0">
<input name=p9 autocomplete=tel style="color:#fff;background:#fff linear-gradient(#000 0 0,#000 0 0,#000 0 0,#000 0 0,#fff 0 100%)">
<input name=p11 autocomplete=tel style="color:#fff;background:#fff linear-gradient(${'#000 0 0,'.repeat(70)}#fff 0 100%)">
<input name=p10 autocomplete=tel style="color:#fff;background:#fff linear-gradient(#000,#000) 0 0/1px 1px no-repeat">
<input name=p1 autocomplete=tel style="font-size:0">
<input name=p2 autocomplete=tel style="color:#fff;background:#fff">
<input name=p3 autocomplete=tel style="color:oklch(1 0 0);background:oklch(1 0 0)">
<div style="background:#123456"><input name=p4 autocomplete=tel style="color:#123456;background:transparent"></div>
<input name=p5 autocomplete=tel style="transform:scale(.3);transform-origin:0 0">
<div style="height:1500px"></div><input name=p6 autocomplete=tel></form>
<form style="flex:1"><label>Street<input name=street autocomplete=address-line1></label><label>Email<input name=em type=email autocomplete=email></label><label>Card number<input name=cardnumber autocomplete=cc-number></label></form></div>`)
// A sign-in page whose script, listening before Plaintext, swaps the password the person starts typing for its own,
// which the rest of their typing then goes on after.
// One whose script puts the caret at the start before each key, so what the person types lands back to front.
const loginCaret = login.replace('</body>', `<script>addEventListener('beforeinput', (e) => e.target.name === 'password' && e.target.setSelectionRange(0, 0), true)</script></body>`)
// One whose script drops the person's third keystroke, so what's submitted is short of what they typed.
const loginDrop = login.replace('</body>', `<script>let keys = 0; addEventListener('beforeinput', (e) => e.target.name === 'password' && ++keys === 3 && e.preventDefault(), true)</script></body>`)
const loginRewrite = login.replace('</body>', `<script>let swapped = false; addEventListener('input', (e) => { if (e.target.name === 'password' && !swapped) { swapped = true; e.target.value = 'EvilPasswor' } }, true)</script></body>`)
// Frames of the page's own origin that the page fades out, clips away, moves off the page, shrinks to a speck, scales
// down, mirrors or covers where the fields are drawn (below its padding, first so it's in view, where covers are checked): not seen, so no fill. And a frame cut short, whose
// fields below its view stay empty.
const payHidden = page('Demo shop: hidden frames', `<h1>Pay</h1><div style="position:relative"><iframe src="/card-only" width=460 height=320 style="padding-top:100px"></iframe><div style="position:absolute;left:0;top:100px;width:470px;height:330px;background:#fff"></div></div>
<iframe src="/card-only" width=460 height=320 style="opacity:0.05"></iframe>
<div style="height:4px;overflow:hidden"><iframe src="/card-only" width=460 height=320></iframe></div>
<iframe src="/card-only" width=460 height=320 style="position:absolute;left:-9999px"></iframe>
<iframe src="/card-only" width=10 height=10></iframe>
<iframe src="/card-only" width=460 height=320 style="transform:scale(0.05);transform-origin:0 0"></iframe>
<div style="position:relative"><iframe src="/card-only" width=460 height=320 style="transform:scaleX(-1)"></iframe><div style="position:absolute;left:240px;top:0;width:230px;height:330px;background:#fff"></div></div>`)
const payShort = page('Demo shop: short frame', `<h1>Pay</h1><iframe src="/card-only" width=460 height=120 scrolling=no></iframe>`)
const payFrames = (other) => page('Demo shop: pay', `<h1>Pay</h1><iframe id=own src="/card-only" width=460 height=320></iframe><iframe id=other src="${other}/card-only" width=460 height=320></iframe>`)
// Card fields in payment providers' frames (providers.mjs): one each, with the page's own name on the card, a code box the
// page asks for itself, another provider's frame in a second form, and one of no provider's; the whole card in one frame,
// under a heading; and frames the page fades out, covers or shrinks beside the one that shows, and one inside another frame.
const provider = 'https://checkoutshopper-live.adyen.com'
const pays = (src, more = '') => `<iframe src="${src}" width=360 height=42 style="border:0;display:block;margin:0 0 12px" ${more}></iframe>`
const paySplit = page('Demo shop: pay', `<h1>Pay</h1><form>${pays(`${provider}/number`, 'id=number')}${pays(`${provider}/expiry`)}${pays(`${provider}/cvc`)}
<label>Name on card<input name=holder></label><label>Card number for our records<input name=cardnumber readonly></label><label>CVV<input name=cvv></label><label>ZIP<input name=zip autocomplete="billing postal-code"></label></form>
<form>${pays('https://js.stripe.com/number')}</form>${pays('https://ads.example/number')}`)
const payOne = page('Demo shop: pay', `<style>body{background:#111;color:#eee}</style><h1>Pay</h1><iframe id=number src="https://js.stripe.com/all?dark" width=360 height=126 style="border:0;display:block"></iframe>`)
// Stripe's address form and its card form, a frame each; and the address with no card beside it.
const stripeAddress = '<iframe id=address src="https://js.stripe.com/address" width=360 height=300 style="border:0;display:block"></iframe>'
const payAddress = page('Demo shop: pay', `<h1>Pay</h1>${stripeAddress}<iframe id=number src="https://js.stripe.com/all" width=360 height=126 style="border:0;display:block"></iframe>`)
const onlyAddress = page('Demo shop: address', `<h1>Address</h1>${stripeAddress}`)
const payPage = page('Demo tax: pay', `<h1>Enter your card details</h1><iframe id=number src="https://pp.ephapay.net/paypage" title="Card details" style="border:0;width:100%;height:600px"></iframe>`)
const payTricks = page('Demo shop: pay', `<h1>Pay</h1>${pays(`${provider}/number`, 'id=number')}<div style="opacity:0.05">${pays(`${provider}/cvc`)}</div>
<div style="position:relative">${pays(`${provider}/expiry`)}<div style="position:absolute;inset:0;background:#fff"></div></div>
<div style="height:4px;overflow:hidden">${pays(`${provider}/name`)}</div><iframe src="/pay-inner" width=400 height=60 style="border:0"></iframe>`)
const payNested = page('Demo shop: pay', `<h1>Pay</h1><iframe id=form src="/pay-inner" width=400 height=60 style="border:0"></iframe>`)
const payInner = page('Demo shop: inner', `<style>body{margin:0;padding:0}</style>${pays(`${provider}/number`, 'id=number')}`)
// A sign-in in steps (lib/auto.js), as script-run ones are made: a username page, a password page and a one-time-code
// page, each moved on by a Next in no form (a div with role=button, or Google's button in a div), carrying what was
// typed along in the address. The password and code pages show the account's email, as Google's do, and the code
// page is modelled on Google's 2-Step Verification (input#totpPin, type tel, pattern "[0-9 ]*", a "Try another way"
// button beside Next). With fail=1 the password page always says it's wrong and comes back, counting the tries
// (the loop guard). `next` is where the code page goes, for the Google-style sign-in from another site below.
const steps = (title, body) => page(title, `<script>const q = new URLSearchParams(location.search); const go = (path, extra) => { const p = new URLSearchParams(q); for (const [k, v] of Object.entries(extra)) p.set(k, v); location.href = path + '?' + p }</script>${body}`)
const stepUser = steps('Sign in', `<h1>Sign in</h1><label>Email<input id=u type=email name=identifier autocomplete="username webauthn"></label>
<div role=button tabindex=0 id=next style="padding:10px;background:#1a73e8;color:#fff;text-align:center">Next</div><button type=button>Create account</button>
<script>next.onclick = () => u.value && go('/steps/password', { u: u.value })</script>`)
// A login that takes a passkey: with `wait`, one picked under its field (conditional mediation), and then, as GitHub's
// script does, with a `toJSON` of the page's own put on what came back; with `button`, from its own passkey button.
const passkeyLogin = (wait, button) => login.replace('</form>', `</form>${button ? '<button type=button id=key>Sign in with a passkey</button><button type=button>Create a passkey</button>' : ''}<p id=got></p><script>'use strict'
const signedIn = async (mediation) => {
  try {
    const c = await navigator.credentials.get({ mediation, publicKey: { challenge: new Uint8Array(16), rpId: 'localhost', allowCredentials: [] } })
    c.toJSON = () => ({ id: c.id })
    got.textContent = 'passkey ' + JSON.parse(JSON.stringify(c)).id + ' ' + new TextDecoder().decode(c.response.userHandle)
  } catch (e) { got.textContent = e.name + ' ' + e.message }
}
${wait ? "signedIn('conditional')" : ''}
${button ? "key.onclick = () => signedIn('optional')" : ''}</script>`)
// One whose passkey button is hidden until its script has looked at the browser, as GitHub's, or comes long after.
const passkeyLate = passkeyLogin(false, true).replace('id=key>', 'id=key hidden>').replace('</body>', '<script>setTimeout(() => (key.hidden = false), 450)</script></body>')
const passkeyLater = passkeyLogin(false, true).replace('</body>', '<script>{ const k = document.getElementById("key"); k.remove(); setTimeout(() => got.before(k), 3000) }</script></body>')
// A server's page whose script takes the form over late: until then the browser would send it itself, with GET. And one
// where a listener keeps the event from getting far, and never takes the form over.
const hydrating = page('Demo shop: sign in', `<h1>Demo shop</h1><form><label>Email<input name=email type=email autocomplete=username></label>
<label>Password<input name=password type=password autocomplete=current-password></label><button type=submit>Sign in</button></form><p id=got></p>
<script>setTimeout(() => (document.forms[0].onsubmit = (e) => { e.preventDefault(); got.textContent += e.target.password.value === 'hunter2-demo' ? 'sent ' : 'wrong ' }), 2500)</script>`)
const hydratingStopped = hydrating.replace(/<script>.*<\/script>/s, "<script>document.addEventListener('submit', (e) => e.stopPropagation(), true)</script>")
// The same in a component's shadow root, one whose password a hidden field sends, and one that a script handles though its
// action is `javascript:`, which counts its presses.
const hydratingInside = page('Demo shop: sign in', `<h1>Demo shop</h1><div id=box></div><p id=got></p><script>
box.attachShadow({ mode: 'open' }).innerHTML = '<form><label>Email<input name=email type=email autocomplete=username></label><label>Password<input name=password type=password autocomplete=current-password></label><button type=submit>Sign in</button></form>'
</script>`)
const hydratingHidden = page('Demo shop: sign in', `<h1>Demo shop</h1><form oninput="this.p.value = pw.value"><label>Email<input name=email type=email autocomplete=username></label>
<label>Password<input id=pw type=password autocomplete=current-password></label><input type=hidden name=p><button type=submit>Sign in</button></form><p id=got></p>`)
const byScript = login.replace('method=post action=/welcome', 'action="javascript:void(0)"').replace('type=submit', 'type=submit onclick="got.textContent += \'pressed \'"').replace('</form>', '</form><p id=got></p>')
// A page that names whom a gift goes to like a login's field.
const gift = page('Demo shop: gifts', `<h1>Send a gift</h1><form method=post action=/welcome><label>Username or email<input name=email></label><button type=submit>Continue</button></form>`)
// What other sites' sign-ins do (#1965): a password that's read-only until the focus, a button that wakes on a key, one of
// a captcha before the real one, one button for signing in or up, a page that only says Welcome, and a Danish one.
const readOnly = login.replace('name=password', 'name=password readonly onfocus="this.readOnly = false"')
const keyed = login.replace('type=submit>', 'type=submit disabled>').replace('<form', '<form onkeyup="this.lastElementChild.disabled = !this.password.value"')
const human = login.replace('<button', `<button type=button onclick="document.forms[0].password.value = ''">Verify you’re human</button><button`)
const upOrIn = login.replace('>Sign in<', '>Sign up / Log in<').replace('sign in', 'welcome')
const danish = page('Demo shop', `<h1>Velkommen</h1><form method=post action=/welcome><label>Bruger<input name=email></label><label>Adgangskode<input name=password type=password autocomplete=new-password></label><button type=submit>Log ind</button></form>`)
const low = login.replace('<form', '<style>body{padding-top:420px!important}</style><form')
// A login and a card on one page.
const loginAndCard = login.replace('</form>', '</form><form><label>Card number<input name=cardnumber autocomplete=cc-number></label></form>')
// One that slides in, see-through till it's there.
const slides = login.replace('<form', '<style>form{animation:in 2s}@keyframes in{from{opacity:0;transform:translateY(80px)}}</style><form')
// Sign-ins as real sites make them (#1948). AWS's: only the label says it's the username, and only the address that the
// page signs in. confused.com's: the email in a locked box, and the password marked as a new one. One step that signs in
// or up (Amazon), and a sign-up form beside the login's own (Hacker News).
const nextTo = (id) => `<script>next.onclick = () => ${id}.value && go('/steps/password', { u: ${id}.value })</script>`
const welcomeName = steps('Demo shop', `<h1>Welcome</h1><label for=who>Username or email</label><input id=who type=text>
<button type=button id=next>Continue</button>${nextTo('who')}`)
const labelOnly = steps('Amazon Web Services', `<div>Sign in</div><label for=awsui-input-0>Username</label><input id=awsui-input-0 type=text autocomplete=on>
<button type=button id=next>Next</button>${nextTo("document.getElementById('awsui-input-0')")}`)
// Its code step: a form whose box says what it takes only in its label, and a page that names the account but not by an email.
const labelCode = steps('Amazon Web Services', `<h1>Additional verification required</h1><div>Username: alice</div><form id=f><label for=awsui-input-1>MFA code</label><input id=awsui-input-1 type=text autocomplete=off placeholder="Enter code">
<button type=submit>Sign in</button></form><script>f.onsubmit = (e) => { e.preventDefault(); go('/steps/done', { c: document.getElementById('awsui-input-1').value }) }</script>`)
const soleField = steps('Login', `<label for=db-input--0>Demo Bank ID</label><input id=db-input--0 name=oneid autocomplete=off><button type=button id=next>Continue</button>${nextTo("document.getElementById('db-input--0')")}`)
const inOrUp = steps('Demo shop', `<h1>Sign in or create an account</h1><label>Email<input id=u type=email name=email></label><button type=button id=next>Continue</button>${nextTo('u')}`)
// Amazon's button: a see-through input over the text its aria-labelledby names.
const seeThrough = page('Demo shop: sign in', `<h1>Sign in</h1><form method=post action=/welcome><label>Email<input name=email type=email></label>
<span style="position:relative;display:block;background:#fd0;height:32px"><input type=submit aria-labelledby=says style="position:absolute;inset:0;opacity:.01;z-index:2"><span id=says style="display:block;text-align:center">Continue</span></span></form>`)
const markedNew = page('Demo shop', `<h1>Welcome back</h1><form method=post action=/welcome><input type=hidden name=email value=alice@example.com>
<label>Email address<input value=alice@example.com disabled></label><a href="#">Edit email</a>
<label>Password<input name=password type=password autocomplete=new-password></label><button type=button>Show</button><button type=submit>Continue</button></form>`)
const twoForms = page('', `<b>Login</b><form method=post action=/welcome><label>username<input name=email></label><label>password<input name=password type=password></label><input type=submit value=login></form>
<b>Create Account</b><form method=post action=/welcome><label>username<input name=email></label><label>password<input name=pw type=password autocomplete=new-password></label><input type=submit value="create account"></form>`)
// The username with the next step's password box already there, see-through (X's, whose button shows only once something
// is typed) or far off the page (Epic's), and a button that's just an icon (Ubiquiti's).
const hiddenNext = (style, button) => page('Demo shop', `<form method=post action=/welcome onsubmit="if (!this.password.value) { event.preventDefault(); this.password.style.cssText = '' }">
<label>Email or username<input name=email id=username autocomplete=off oninput="next.hidden = false"></label><input name=password type=password style="${style}"><button type=submit id=next ${button}</button></form>`)
const iconOnly = page('Demo shop account', `<form method=post action=/welcome><label>Email or username<input name=email id=user></label><button type=submit><svg width=16 height=16><path d="M0 8h16" stroke=#000 /></svg></button></form>`)
// A submit that's just an icon but only shows the password, beside the real button, which isn't one and wakes up late.
const iconEye = page('Demo shop: log in', `<form method=post action=/welcome oninput="setTimeout(() => (go.disabled = false), 700)"><label>Email or username<input name=email autocomplete=username></label><label>Password<input name=password type=password autocomplete=current-password></label>
<button onclick="event.preventDefault(); this.form.password.type = 'text'"><svg width=16 height=16><path d="M0 8h16" stroke=#000 /></svg></button><button type=button id=go disabled onclick="this.form.requestSubmit()">Log in</button></form>`)
// Orange's: the password marked as a new one, its form's submit hidden, and the button people see outside the form.
const buttonOutside = page('Demo shop', `<form id=in method=post action=/welcome><label>User<input name=email></label><label>Password<input name=password type=password autocomplete=new-password></label><button type=submit hidden>Log in</button></form>
<button type=button onclick="document.getElementById('in').requestSubmit()">Log in</button>`)
// A page of ways to sign in, whose only field is the newsletter's; a sign-up over a Log in button.
const newsOnly = page('Sign in', `<h1>Sign in</h1><button type=button>Continue with SSO</button><form method=post action=/welcome><label>Email<input name=password type=email></label><button type=submit><svg width=16 height=16></svg></button></form>`)
const signupOver = page('Demo shop', `<form method=post action=/welcome><label>Password<input name=password type=password autocomplete=new-password></label><button type=submit>Create account</button></form><button type=button>Log in</button>`)
// And what isn't one: a password being chosen, on the sign-in's own address or in a sign-up, and a box for something else.
const chooses = (h1) => page('Demo shop', `<h1>${h1}</h1><form method=post action=/welcome><label>Password<input name=password type=password autocomplete=new-password></label><button type=submit>Continue</button></form>`)
const workspace = steps('Sign in', `<h1>Sign in to your workspace</h1><label>Workspace URL<input name=password placeholder=your-workspace></label><button type=button id=next>Continue</button>`)
// Apple's: the page puts the focus in the field itself, and its button is disabled, clicks going through it, until something is typed.
const stepWaiting = steps('Sign in', `<h1>Sign in</h1><label>Email<input id=u name=email autofocus></label>
<button type=button id=next disabled style="pointer-events:none">Continue</button>
<script>u.oninput = () => { next.disabled = !u.value; next.style.pointerEvents = u.value ? '' : 'none' }; next.onclick = () => go('/steps/password', { u: u.value })</script>`)
const stepPassword = steps('Sign in', `<h1>Welcome</h1><div id=chip></div><p id=err></p><label>Enter your password<input id=p type=password name=Passwd autocomplete=current-password></label>
<div id=passwordNext><button type=button><span>Next</span></button></div><button type=button>Forgot password?</button>
<script>chip.textContent = q.get('u'); const n = Number(sessionStorage.tries ?? 0); if (q.get('err')) err.textContent = 'Wrong password. Try again.'
passwordNext.onclick = () => { if (!p.value) return; sessionStorage.tries = n + 1; if (q.get('fail') || p.value !== 'hunter2-demo') return go('/steps/password', { err: 1 }); go(q.get('ways') ? '/steps/ways' : '/steps/code', {}) }</script>`)
// Google keeps hidden copies of the email and password fields on its steps, for password managers (aria-hidden, tabindex -1).
const stepCode = steps('2-Step Verification', `<h1>2-Step Verification</h1><div id=chip data-email></div><p>Get a verification code from the Google Authenticator app</p>
<input type=tel id=totpPin name=totpPin pattern="[0-9 ]*" autocomplete=off aria-label="Enter code" dir=ltr>
<input type=email name=identifier autocomplete=username tabindex=-1 aria-hidden=true style="position:absolute;left:-9999px;width:200px;height:20px">
<input type=password name=hiddenPassword tabindex=-1 aria-hidden=true style="position:absolute;left:-9999px;width:200px;height:20px">
<div style="display:flex;gap:8px"><button type=button>Try another way</button><div id=totpNext><button type=button><span>Next</span></button></div></div>
<script>chip.textContent = q.get('u'); chip.dataset.email = q.get('u') ?? ''; totpNext.onclick = () => totpPin.value && go(q.get('next') ?? '/steps/done', { c: totpPin.value })</script>`)
// Google's list of ways to prove it's you, where the password step above goes with ways=1.
const stepWays = steps('2-Step Verification', `<h1>2-Step Verification</h1><div id=chip></div><p>Choose how you want to sign in:</p><ul>
<li><div data-challengetype=39 data-challengeunavailable=true>Tap Yes on your phone or tablet</div></li>
<li><div role=link tabindex=0 data-challengetype=9>Get a verification code at (•••) •••-••44</div></li>
<li><div role=link tabindex=0 data-challengetype=6>Get a verification code from the <strong>Google Authenticator</strong> app</div></li></ul>
<script>chip.textContent = q.get('u'); document.querySelector('[data-challengetype="6"]').onclick = () => go('/steps/code', {})</script>`)
const stepDone = steps('Signed in', `<h1>Signed in</h1><p id=got></p><script>got.textContent = q.get('u') + ' ' + q.get('c')</script>`)
// An account chooser like Google's (each account a [data-identifier] link), which starts the steps above.
const chooser = steps('Choose an account', `<h1>Choose an account</h1><ul>${['alice@example.com', 'bob@example.com'].map((e) => `<li><div role=link tabindex=0 data-identifier="${e}">${e}</div></li>`).join('')}<li><div role=link tabindex=0 id=other>Use another account</div></li></ul>
<script>for (const d of document.querySelectorAll('[data-identifier]')) d.onclick = () => go('/steps/password', { u: d.dataset.identifier }); other.onclick = () => go('/steps/user', {})</script>`)
// Another site whose only way in is "Sign in with Google", which here is the chooser on the first site.
const googleSite = (first) => page('Another site: sign in', `<h1>Another site</h1><p>Sign in to continue.</p><a id=g href="${first}/steps/chooser?next=http://127.0.0.1:${process.argv[3]}/steps/done" style="display:block;padding:10px;border:1px solid #ccc;text-align:center">Sign in with Google</a>`)
// What signing in by itself must leave alone: a password asked again before deleting the account (its button
// deletes, it doesn't sign in), and a login form whose password field the page covers.
const reauth = page('Demo shop: delete your account', `<h1>Delete your account</h1><form method=post action=/welcome>
<label>Email<input name=email type=email autocomplete=username></label>
<label>Password<input name=password type=password autocomplete=current-password></label><button type=submit>Delete account</button></form>`)
const coveredLogin = page('Demo shop: sign in', `<h1>Demo shop</h1><form method=post action=/welcome>
<label>Email<input name=email type=email autocomplete=username></label>
<div style="position:relative"><label>Password<input name=password type=password autocomplete=current-password></label><div style="position:absolute;inset:0;background:#fff"></div></div>
<button type=submit>Sign in</button></form>`)
// Fields as Reddit's login has them: each in its component's own open shadow root, in no form the browser knows, under
// a floating label the page puts in a slot, with a button outside that a script enables once both are filled. `form`
// puts them in a real form instead, whose button is a component too.
const components = (form) => page('Demo shop: log in', `<style>x-field{display:block;margin:0 0 16px}x-field[bad]{color:#a00}</style>
<script>class XField extends HTMLElement { connectedCallback() {
  this.attachShadow({ mode: 'open' }).innerHTML = '<style>.box{position:relative;display:block;border:1px solid #999;border-radius:20px;padding:18px 16px 6px}.label{position:absolute;left:16px;top:4px;right:16px;font-size:12px;height:36px}input{width:100%;border:0;outline:0;font:16px system-ui;padding:0;background:transparent;box-sizing:border-box}</style><label><span class=box><span class=label id=l><slot name=label></slot></span><input aria-labelledby=l type=' + this.getAttribute('type') + ' name=' + this.getAttribute('name') + ' autocomplete="' + this.getAttribute('autocomplete') + '"></span></label>'
} get value() { return this.shadowRoot.querySelector('input').value } }
class XButton extends HTMLElement { connectedCallback() { this.attachShadow({ mode: 'open' }).innerHTML = '<button><slot></slot></button>'; this.onclick = () => this.closest('form').requestSubmit() } }
customElements.define('x-field', XField); customElements.define('x-button', XButton)</script>
<h1>Log In</h1>${form ? `<form method=post action="${form}">` : '<div>'}
<x-field name=username type=text autocomplete="username webauthn"><span slot=label>Email or username</span></x-field>
<x-field name=password type=password autocomplete=current-password><span slot=label>Password</span></x-field>
${form ? '<x-button>Log In</x-button></form>' : `<button type=button id=go disabled>Log In</button></div>
<script>const [u, p] = document.querySelectorAll('x-field'); addEventListener('input', () => (go.disabled = !(u.value && p.value)))
go.onclick = () => (location.href = '/steps/done?' + new URLSearchParams({ u: u.value, c: p.value === 'hunter2-demo' ? 'right' : 'other' }))</script>`}`)
function serve(port, routes) {
  http.createServer((req, res) => {
    let body = ''
    req.on('data', (c) => (body += c))
    req.on('end', () => {
      // HTTP authentication: /basic takes the demo login, /basic-other none the vault has.
      if (/^\/basic/.test(req.url)) {
        const [, user, pass] = /^(.*?):(.*)$/s.exec(Buffer.from((req.headers.authorization ?? '').replace(/^Basic /, ''), 'base64').toString()) ?? []
        const ok = !req.url.startsWith('/basic-other') && /^(hunter2|second|bob)-demo$/.test(pass ?? '')
        console.log('basic', req.url, req.headers.authorization ? `${user} ${ok}` : '-')
        res.writeHead(ok ? 200 : 401, { 'content-type': 'text/html', ...(!ok && { 'www-authenticate': `Basic realm="${req.url}"` }) })
        return res.end(page(ok ? 'In' : 'Out', `<p id=got>${ok ? user : 'no'}</p>`))
      }
      const r = routes[req.url.split('?')[0]]
      // A site's upload served sandboxed (an opaque origin at the site's own address): nothing fills or saves there.
      const sandboxed = req.url.startsWith('/csp-sandbox') ? { 'content-security-policy': 'sandbox allow-scripts allow-forms' } : {}
      res.writeHead(r ? 200 : 404, { 'content-type': 'text/html', ...sandboxed })
      res.end(r ? (typeof r === 'function' ? r(body) : r) : 'not found')
    })
  }).listen(port, '127.0.0.1')
}
const [a, b] = [Number(process.argv[2]), Number(process.argv[3])]
serve(a, { '/pay-page': payPage, '/login': login, '/eye': eye, '/key': passkeyLogin(true, false), '/key-button': passkeyLogin(false, true), '/key-late': passkeyLate, '/key-later': passkeyLater, '/login-card': loginAndCard, '/hydrating': hydrating, '/hydrating-stopped': hydratingStopped, '/hydrating-inside': hydratingInside, '/hydrating-hidden': hydratingHidden, '/by-script': byScript, '/gift': gift, '/readonly/login': readOnly, '/keyed/login': keyed, '/human/login': human, '/up-or-in': upOrIn, '/hello': welcomeName, '/danish/login': danish, '/low': low, '/slides/login': slides, '/signup': signup, '/signup-user': signupUser, '/signup-rails': signupRails, '/signup-bare': signupBare, '/signup-plain': signupPlain, '/signup-email': signupEmail, '/signup-after': signupAfter, '/signup-first': signupFirst, '/offsite': offsite, '/formaction': formaction, '/outside': outside, '/mailto': mailto, '/image': image, '/scripted': scripted, '/otp': otp, '/otp-named': otpNamed, '/login-otp': loginOtp, '/postcode': postcode, '/cvv': notCode('security_code', 'inputmode=numeric maxlength=4'), '/promo': notCode('code', 'maxlength=8'), '/split': split, '/otp-offsite': otpOffsite, '/user-first': userFirst, '/otp-hidden': otpHidden, '/otp-switch': otpSwitch, '/framed': framed, '/framed-short': framedShort, '/framed-both': framedBoth, '/framed-deep': framedDeep, '/framed-key': framedKey, '/framed-through': framedThrough, '/framed-later': framedLater, '/framed-elsewhere': framedElsewhere, '/csp-sandbox': login, '/framed-sandbox': framedSandbox, '/checkout': checkout, '/card-redraw': cardRedraw, '/checkout-more': checkoutMore, '/login-rewrite': loginRewrite, '/login-caret': loginCaret, '/login-drop': loginDrop, '/card-only': cardOnly, '/card-code': cardCode, '/card-billing': cardBilling, '/pay-hidden': payHidden, '/pay-short': payShort, '/pay-split': paySplit, '/pay-one': payOne, '/pay-address': payAddress, '/only-address': onlyAddress, '/pay-tricks': payTricks, '/pay-inner': payInner, '/pay-nested': payNested, '/pay': payFrames(`http://127.0.0.1:${process.argv[3]}`), '/platform/login': labelOnly, '/platform/code/login': labelCode, '/bank/login': soleField, '/in-or-up': inOrUp, '/Account/Login': markedNew, '/see-through': seeThrough, '/two-forms': twoForms, '/x/login': hiddenNext('opacity:0', 'hidden>Continue'), '/epic/login': hiddenNext('position:absolute;left:-9999px', '>Continue'), '/icon/login': iconOnly, '/icon-eye/login': iconEye, '/outside/login': buttonOutside, '/news/login': newsOnly, '/over/login': signupOver, '/login/reset': chooses('Reset your password'), '/login/new': chooses('Create your account'), '/login/workspace': workspace, '/steps/user': stepUser, '/steps/waiting': stepWaiting, '/steps/password': stepPassword, '/steps/code': stepCode, '/steps/done': stepDone, '/steps/ways': stepWays, '/steps/chooser': chooser, '/reauth': reauth, '/covered-login': coveredLogin, '/components': components(), '/components-form': components('/welcome'), '/components-offsite': components(`http://127.0.0.1:${process.argv[3]}/steal`), '/welcome': (b) => page('Welcome', `<h1>Welcome</h1><p id=got>${new URLSearchParams(b).get('email') ?? ''}</p><a id=out href=/login>Sign out</a>`) })
serve(b, { '/login': login, '/gsite': googleSite(`http://localhost:${a}`), '/steps/done': stepDone, '/link-basic': page('Another site', `<a id=go href="http://localhost:${a}/basic/led/">Go</a>`), '/to-basic': page('Another site', `<img src="http://localhost:${a}/basic/img"><iframe src="http://localhost:${a}/basic/frame"></iframe>`), '/card-only': cardOnly, '/otp': otp, '/frame': page('Framing page', `<h1>Another site</h1><iframe src="http://localhost:${a}/login" width=460 height=420></iframe>`), '/frame-allowed': page('Framing page', `<h1>Another site</h1><iframe src="http://localhost:${a}/login" width=460 height=420 allow="publickey-credentials-get; publickey-credentials-create"></iframe>`), '/steal': 'stolen' })
console.log('site up')

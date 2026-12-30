// Runs in web pages' top frames, in the frames of a page's own origin (OWN below; own-frame.js has it put there), in
// companies' own sign-in frames (FRAMED) and in payment providers' card frames (PAYS). It never sees a saved secret
// until the person picks an item in
// Plaintext's popup or account picker, presses the shortcut, or a sign-in goes
// on by itself (lib/auto.js decides, DESIGN "Signing in by itself"); it fills,
// presses the page's own button when asked to, reports the login step it sees,
// and tells the background about a submitted login, which the person then saves
// from the popup. Nothing it draws depends on what's saved: the picker is the
// extension's own page in a frame, which this only places. Its little UI lives
// in a closed shadow root and acts only on real clicks (isTrusted).
;(() => {
  // A sandboxed document (a CSP sandbox, or a sandboxed frame) has an opaque origin whatever its address says, so a
  // site's uploads served that way are not the site: nothing here runs there, as in passkeys-relay.js.
  if (globalThis.__plaintext || window.origin !== location.origin) return
  globalThis.__plaintext = true
  const TOP = window.top === window
  const FIELDS = globalThis.plaintextFields
  /** This window and those around it, up to the page's. */
  const WINDOWS = [window]
  while (WINDOWS.at(-1) !== window.top) WINDOWS.push(WINDOWS.at(-1).parent)
  /** A frame of the page's own origin with nothing but such frames around it: a login page like the top one. Its list is
   *  drawn over the page (`PAGE`), since the frame may be too small to hold it. */
  const OWN =
    !TOP &&
    WINDOWS.every((w) => {
      try {
        return w.location.origin === location.origin
      } catch {
        return false
      }
    })
  const PAGE = OWN ? window.top : window
  /** A company's sign-in that its own pages frame (Apple's in App Store Connect and iCloud): a login page like a top
   *  one. The background answers it only in that company's pages (lib/tabs.js `loginPage`). */
  const FRAMED = !TOP && Object.hasOwn(FIELDS.LOGINS, location.origin)
  /** A payment provider's frame, right in the page or one frame deeper (`DEEP`): it takes a card, and nothing else here
   *  is for it. The page around it draws the list and says whether the frame is really seen (`cardFrames`), as this
   *  can't; so does the frame in between, which the background takes only from the page's own site (lib/fields.js
   *  `around`). */
  const DEEP = window.parent !== window.top
  const PAYS = !TOP && (!DEEP || window.parent.parent === window.top) && FIELDS.PAYS.includes(location.origin)

  const ask = (msg) => chrome.runtime.sendMessage(msg).then((r) => r?.ok ?? null, () => null)
  /** Plaintext's own element in the page, which `seen` doesn't count as covering a field: the
   *  picker sits over the form while it signs in. Only this very element, so a page's own can't pass for it. */
  let ownUi = null
  /** The showing picker's box, if any (set by the top frame's part below). */
  let ownUiBox = null
  const inBox = (b, x, y) => Boolean(b) && x >= b.left && x <= b.right && y >= b.top && y <= b.bottom

  // ---------- Fields inside web components ----------
  //
  // Some sites (Reddit) keep each field in its component's own shadow root, where the page's querySelectorAll doesn't
  // look, a field has no `form`, and the page's listeners see the component as an event's target. These see the page
  // as it's drawn instead. Open roots only: a closed one can't be read.

  const rootOf = (n) => Node.prototype.getRootNode.call(n)
  /** The component whose shadow root holds `n`, or null. */
  const componentOf = (n) => (rootOf(n).nodeType === Node.DOCUMENT_FRAGMENT_NODE ? (rootOf(n).host ?? null) : null)
  /** `n` with every component around it, the outermost first. */
  function nested(n) {
    const out = [n]
    for (let c = componentOf(n); c; c = componentOf(c)) out.unshift(c)
    return out
  }
  /** Whether `a` has `b` in it, or in a component in it. */
  const holds = (a, b) => nested(b).some((n) => a.contains(n))
  /** Whether `a` comes before `b` in the page (a component before what's in it). */
  function precedes(a, b) {
    const [p, q] = [nested(a), nested(b)]
    const i = p.findIndex((n, i) => n !== q[i])
    if (i < 0) return p.length < q.length
    return Boolean(q[i] && p[i].compareDocumentPosition(q[i]) & Node.DOCUMENT_POSITION_FOLLOWING)
  }
  /** The element `a` is drawn in. */
  const drawnIn = (a) => a.assignedSlot ?? a.parentElement ?? componentOf(a)
  /** The page's open shadow roots, looked up once for everything one event or timer does. */
  let found = null
  function shadowRoots() {
    if (found) return found
    found = []
    const look = (scope) => {
      for (const e of scope.querySelectorAll('*')) {
        if (!e.shadowRoot) continue
        found.push(e.shadowRoot)
        look(e.shadowRoot)
      }
    }
    look(document)
    queueMicrotask(() => (found = null))
    return found
  }
  /** `scope.querySelectorAll(selector)`, with what's in the components in `scope`, in the page's order. */
  function all(selector, scope = document) {
    const out = [...scope.querySelectorAll(selector)]
    const inner = shadowRoots().flatMap((r) => (scope === document || holds(scope, r.host) ? [...r.querySelectorAll(selector)] : []))
    return inner.length ? [...out, ...inner].sort((a, b) => (precedes(a, b) ? -1 : 1)) : out
  }
  /** The form a field or button is in: its own, or the one around its component. */
  function formOf(el) {
    if (el.form) return el.form
    for (let c = componentOf(el); c; c = componentOf(c)) {
      const form = c.closest('form')
      if (form) return form
    }
    return null
  }
  /** The nearest element around `n` that `selector` matches, components crossed. */
  function closestTo(n, selector) {
    for (const x of nested(n).reverse()) {
      const hit = x.closest?.(selector)
      if (hit) return hit
    }
    return null
  }
  /** What an event happened on, in whichever component. */
  const target = (e) => e.composedPath()[0] ?? e.target
  /** The element with the focus, in whichever component. */
  function focused() {
    let a = document.activeElement
    while (a?.shadowRoot?.activeElement) a = a.shadowRoot.activeElement
    return a
  }
  /** What's drawn at a point of `scope` (a document), the top first: a component's own pieces just over it. */
  const stackAt = (scope, x, y) =>
    scope
      .elementsFromPoint(x, y)
      .filter((e) => rootOf(e) === scope)
      .flatMap((e) => (e.shadowRoot ? [...stackAt(e.shadowRoot, x, y), e] : [e]))
  /** The elements that name a field: its labels, and what its aria-labelledby points to. */
  const labelsOf = (el) => [...(el.labels ?? []), ...(el.getAttribute('aria-labelledby') ?? '').split(/\s+/).flatMap((id) => (id ? [...rootOf(el).querySelectorAll(`#${CSS.escape(id)}`)] : []))]
  /** Whether `a` is drawn in `l`, put there by the page or by a component. */
  const drawnWithin = (l, a) => {
    for (; a; a = drawnIn(a)) if (a === l) return true
    return false
  }

  // ---------- Finding fields ----------

  function shown(el) {
    const r = el.getBoundingClientRect()
    return r.width > 0 && r.height > 0 && getComputedStyle(el).visibility !== 'hidden'
  }
  // Not a copy kept from people: Google's steps keep hidden email and password fields for password managers to read
  // (aria-hidden, out of the tab order), which would make its code step look like a password step.
  const kept = (el) => closestTo(el, '[aria-hidden=true]') || (el.localName === 'input' && el.getAttribute('tabindex') === '-1')
  const usable = (el) => !el.disabled && !el.readOnly && shown(el) && !kept(el)
  // An empty field that's read-only until it gets the focus, as sites do to keep browsers' own autofill out.
  const wakes = (el) => el.readOnly && !el.value && !el.disabled && shown(el) && !kept(el)
  // A password box marked as a one-time-code field is the code's, not the password's, and a card's security code is no
  // password either.
  const passwords = (scope = document) => all('input[type=password]', scope).filter((i) => (usable(i) || wakes(i)) && !codeLike(i) && !tokenOf(i))
  const TEXTY = ['text', 'email', 'tel', '']

  // A one-time-code field: marked so, or a short numeric field named for it
  // (not a card's security code, a postcode or a promo code), or the first of
  // six boxes, one per digit. The name is read as words, camelCase
  // split, so Google's 2-Step Verification box (`totpPin`, type tel, pattern
  // "[0-9 ]*") counts, and so do `otp_code`, `twoFactorToken` and the like; a
  // code sent by text or email (Google's `idvPin`) isn't the login's TOTP, and
  // isn't named for one. Or its label says it's an authenticator app's (AWS's `awsui-input-0`, "MFA code").
  const CODE_NAME = /^(code|one ?time ?(code|password|pin)|(otp|totp|2fa|mfa|tfa|auth|authentication|two ?factor) (code|token|pin)|((app|google|authenticator) )?(otp|totp|2fa|mfa|tfa)( (code|token|pin|value|input))?)$/
  const words = (s) => String(s ?? '').replace(/([a-z])([A-Z])/g, '$1 $2').toLowerCase().replace(/[_\-.[\]]+/g, ' ').trim()
  /** The six boxes in a row that take a code's digits, when `i` is one of them and they're marked or named for a code. */
  function digitBoxes(i) {
    const one = (x) => x.maxLength === 1 && [...TEXTY, 'number'].includes(x.type)
    if (!one(i)) return null
    const row = all('input', formOf(i) ?? document).filter((x) => one(x) && !x.disabled && !x.readOnly && shown(x) && !closestTo(x, '[aria-hidden=true]'))
    const top = (x) => x.getBoundingClientRect().top
    if (row.length !== 6 || !row.includes(i) || row.some((x) => Math.abs(top(x) - top(row[0])) > 4)) return null
    const says = row.map((x) => `${words(x.name)} ${words(x.id)} ${x.getAttribute('aria-label') ?? ''}`).join(' ')
    if (/promo|coupon|voucher|gift|invit|refer|postal|post ?code|zip|(?<![a-z])pin(?![a-z])/i.test(says)) return null
    return row.some((x) => /\bone-time-code\b/.test(x.autocomplete)) || /(?<![a-z])(code|otp|totp|2fa|mfa|digit|verification)/i.test(says) ? row : null
  }
  function codeLike(i) {
    if (i.maxLength === 1) return Boolean(digitBoxes(i))
    if (i.maxLength > 0 && i.maxLength < 4) return false
    if (/\bone-time-code\b/.test(i.autocomplete)) return true
    const numeric = i.inputMode === 'numeric' || ['tel', 'number'].includes(i.type) || /\\d|0-9/.test(i.pattern)
    return [...TEXTY, 'number'].includes(i.type) && !(i.maxLength > 10) && ((numeric && (CODE_NAME.test(words(i.name)) || CODE_NAME.test(words(i.id)))) || FIELDS.saysAppCode(reads(i)))
  }
  /** The page's one-time-code field, if it has exactly one (or one split over boxes: the first of them). */
  function codeField() {
    const codes = all('input').filter((i) => usable(i) && codeLike(i))
    return codes.length === 1 || (codes[0] && digitBoxes(codes[0])?.length === codes.length) ? codes[0] : null
  }

  /** The username field that goes with a password field (or the page's only one). */
  function usernameFor(pw) {
    const inputs = all('input', (pw && formOf(pw)) ?? document).filter((i) => i === pw || ((usable(i) || (wakes(i) && /user|mail|login/i.test(`${i.autocomplete} ${i.name} ${i.id}`))) && TEXTY.includes(i.type) && !codeLike(i)))
    const before = pw ? inputs.slice(0, inputs.indexOf(pw)).reverse() : inputs
    const texty = before.filter((i) => i !== pw)
    // (Apple's sign-in says only `account_name_text_field`.)
    const named = texty.find((i) => /username|email/.test(i.autocomplete)) ?? texty.find((i) => /user|mail|login|account_name_text_field/i.test(`${i.name} ${i.id}`))
    if (named || pw) return named ?? texty[0] ?? null
    // Without a password field (a username-first page), only a field that says what it is, in its label where its name
    // doesn't (AWS's is `awsui-input-0`, labelled "Username"), or the only one on a page that signs in ("Deutsche Bank ID").
    const labelled = texty.find((i) => FIELDS.saysUsername(reads(i)))
    if (labelled) return labelled
    const [only, more] = texty.filter((i) => !FIELDS.saysNotUsername(`${words(i.name)} ${words(i.id)} ${reads(i)}`))
    const b = only && !more && !saysOther(only) && submitFor(only, true)
    return b && signsInHere(b) && !signsUpHere(b) ? only : null
  }
  /** What the person reads at a field: its label and its placeholder. */
  const reads = (el) => {
    const { label, placeholder } = describe(el)
    return `${label} ${placeholder}`
  }

  /** Clearly a sign-in's field, not a newsletter's in the footer: a password, or named or labelled as a username. */
  const forLogin = (f) => f.type === 'password' || /user|log ?in/i.test(`${f.autocomplete} ${f.name} ${f.id} ${reads(f)}`)

  /** What the page says it's for: its title, its headings and the button `b` that moves it on. */
  const pageSays = (b) => [document.title, ...all('h1, h2').map((h) => h.textContent), label(b)]
  /** It says it signs in, there or in its address (/Account/Login, or X's ?mode=login), or is only a sign-in. */
  const signsInHere = (b) => FRAMED || [...pageSays(b), words(location.pathname)].some(FIELDS.signsIn) || /[?&]\w+=(log|sign)[-_]?in(&|$)/i.test(location.search)
  /** It says it signs up or subscribes, and not that the same step signs in ("Sign in or create an account"). */
  const signsUpHere = (b) => (FIELDS.signingUp(label(b)) && !FIELDS.signsInOrUp(label(b))) || (pageSays(b).some(FIELDS.signingUp) && !pageSays(b).some(FIELDS.signsInOrUp))
  /** A login's password though it's marked as a new one, as sites do to keep browsers' own autofill out (TikTok): the
   *  only one of its form, on a page that signs in, with nothing about signing up or choosing a password. */
  function loginAnyway(p) {
    if (passwords(formOf(p) ?? document).length !== 1) return false
    const b = submitFor(p, true)
    // Its form's own button, where that shows one (Orange's is hidden, its Entrar outside the form): not a "Log in" further down a sign-up page.
    // (NetEase's sign-in frame has a link for a button.)
    if (b ? formOf(p) && formOf(b) !== formOf(p) && submits(formOf(p)).some(shown) : !FRAMED) return false
    return signsInHere(b) && !signsUpHere(b) && ![...pageSays(b), words(location.pathname), reads(p)].some(FIELDS.newPassword)
  }
  const forNew = (p) => /new-password/.test(p.autocomplete) && !loginAnyway(p)

  // Each field's value as the person last made it, typing or pasting text in (or as Plaintext filled its password),
  // so a password a page's script put there is never offered as an update of a saved login. The page's own listeners
  // can run before and after these and change the field, or the caret, around the person's edit, so an edit counts
  // only when what it leaves is exactly what the field held before it, as the person made it, with the text the
  // browser said was going in added at the end, or taken off the end (`edited`): nothing else. Setting the value never
  // counts, nor execCommand, whose input event is trusted but comes with no beforeinput.
  const made = new WeakMap()
  const edits = new WeakMap()
  const composing = new WeakMap()
  // An empty field is clean too, whoever emptied it (a sign-in page clears a refused password): what's typed into it is
  // all the person's.
  const clean = (t) => t.value === '' || made.get(t) === t.value
  document.addEventListener(
    'compositionstart',
    (e) => {
      const t = target(e)
      if (!e.isTrusted || !(t instanceof HTMLInputElement)) return
      const all = t.value && t.selectionStart === 0 && t.selectionEnd === t.value.length
      const end = (n) => n == null || n === t.value.length
      composing.set(t, all ? '' : clean(t) && end(t.selectionStart) && end(t.selectionEnd) ? t.value : null)
    },
    true,
  )
  document.addEventListener(
    'beforeinput',
    (e) => {
      const t = target(e)
      if (!e.isTrusted || !(t instanceof HTMLInputElement)) return
      // Dropped text is the page's choice (it sets what a drag carries), so it never counts. A field drops the line
      // breaks a paste ends with and makes the others spaces, so they're taken the same way here.
      const raw = e.inputType === 'insertFromDrop' ? null : (e.data ?? e.dataTransfer?.getData('text/plain') ?? (/^delete/.test(e.inputType) ? '' : null))
      const data = raw?.replace(/[\r\n]+$/, '').replace(/\r\n|\r|\n/g, ' ') ?? null
      // The last edit never went in (the page cancelled it, or a maxlength held it back): what's left isn't all the
      // person typed.
      if (edits.get(t)) made.delete(t)
      edits.set(t, data == null ? null : { before: t.value, data, start: t.selectionStart, end: t.selectionEnd, clean: clean(t), type: e.inputType, base: composing.get(t) })
    },
    true,
  )
  document.addEventListener(
    'input',
    (e) => {
      const t = target(e)
      if (!(t instanceof HTMLInputElement) || !e.isTrusted) return
      const edit = edits.get(t)
      edits.delete(t)
      // A paste the field's maxlength cut short went in as far as it fits.
      const fits = edit && t.maxLength > 0 && t.value.length === t.maxLength && { ...edit, data: edit.data.slice(0, t.maxLength - (edit.start === 0 && edit.end === edit.before.length ? 0 : edit.before.length)) }
      if (edit && (FIELDS.edited(edit, t.value) || (fits && FIELDS.edited(fits, t.value)))) made.set(t, t.value)
      else made.delete(t)
    },
    true,
  )

  /** `mine`: a password Plaintext filled, which counts as the person's (a username or code it filled doesn't, so a
   *  page that makes that field a password field can't have it offered as one). */
  function setValue(el, value, mine) {
    el.focus()
    // While Plaintext's popup has the focus, the browser holds this field's focus event back until the popup closes;
    // Apple's sign-in ignores a value that comes before it.
    if (!document.hasFocus()) for (const [type, bubbles] of [['focus', false], ['focusin', true]]) el.dispatchEvent(new FocusEvent(type, { bubbles, composed: true }))
    // Some pages enable their button only on a key (which names none here).
    const key = (type) => el.dispatchEvent(new KeyboardEvent(type, { key: 'Unidentified', bubbles: true, composed: true }))
    key('keydown')
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(el, value)
    if (mine) made.set(el, value)
    else made.delete(el)
    el.dispatchEvent(new Event('input', { bubbles: true, composed: true }))
    key('keyup')
    el.dispatchEvent(new Event('change', { bubbles: true }))
  }

  // Where the form can send what's filled: its action and every submit
  // button's formaction, as the browser resolves them (<base> included), read
  // through the prototypes so fields named "action" can't stand in for them.
  const getter = (proto, name) => Object.getOwnPropertyDescriptor(proto, name).get
  const formActionOf = getter(HTMLFormElement.prototype, 'action')
  const formElements = getter(HTMLFormElement.prototype, 'elements')
  const buttonAction = getter(HTMLButtonElement.prototype, 'formAction')
  const inputAction = getter(HTMLInputElement.prototype, 'formAction')
  /** Every control of the form, including buttons outside it that join with form="…" (image inputs aren't in
   *  `elements`, nor is what's in a component, so they're looked up too). */
  const controls = (form) => [...new Set([...formElements.call(form), ...all('button, input[type=submit], input[type=image]')])].filter((b) => formOf(b) === form)
  const submits = (form) => controls(form).filter((b) => (b instanceof HTMLButtonElement ? b.type === 'submit' : b instanceof HTMLInputElement && /^(submit|image)$/.test(b.type)))
  function destinations(el) {
    const form = el && formOf(el)
    if (!form) return []
    const out = new Set([formActionOf.call(form)])
    for (const b of controls(form)) {
      if (b instanceof HTMLButtonElement || (b instanceof HTMLInputElement && /^(submit|image)$/.test(b.type))) {
        out.add((b instanceof HTMLButtonElement ? buttonAction : inputAction).call(b))
      }
    }
    return [...out]
  }

  /** The fields a fill fills: the password, the username and the one-time
   *  code, which goes with the login's own form, or alone on a code step (where
   *  a username field elsewhere, say a newsletter's, isn't the login's). */
  function loginFields() {
    const pw = passwords().find((p) => !/new-password/.test(p.autocomplete)) ?? passwords().find((p) => !forNew(p)) ?? null
    const code = codeField()
    let user = usernameFor(pw)
    // On a code step, a username field in another form is the login's only if
    // it's marked as one (a newsletter's email, say, isn't) and the code field
    // isn't (then it's an invite or promo code, and the page is the username step).
    if (!pw && code && user && formOf(user) !== formOf(code) && !(/\busername\b/.test(user.autocomplete) && !/\bone-time-code\b/.test(code.autocomplete))) user = null
    const login = pw ?? user
    return { pw, user, otp: code && (!login || formOf(code) === formOf(login)) ? code : null }
  }

  /** Without the password field when it's only there for the next step, while the username's is seen: see-through (X's) or
   *  far off the page (Epic's). Not one that's just covered or scrolled away, which goes with the username. */
  function thisStep({ pw, user, otp }) {
    const drawn = (el) => {
      const r = el.getBoundingClientRect()
      return r.right + scrollX > 0 && r.bottom + scrollY > 0 && (el.checkVisibility?.({ opacityProperty: true }) ?? true)
    }
    return { pw: pw && user && !drawn(pw) && seen(user) ? null : pw, user, otp }
  }

  /** Fill the login form, and the one-time-code field. The background has
   *  checked the item belongs to this page, and sends the code (`''` when the
   *  login has none) only once this asks for it. */
  /** This document is the page `origin` names: not one that navigated since, and not a sandboxed one (whose
   *  origin is opaque whatever its address says). */
  const at = (origin) => location.origin === origin && window.origin === origin

  /** `submit`: an automatic sign-in, or a pick in the account picker; `view`: such a pick while Sign in automatically is
   *  off, which presses nothing. Then every field it fills must be one the person can see (`seen`, as cards are held to: not hidden, faded, clipped, moved away or covered), a username
   *  field that isn't is left out (a hidden copy beside the real one), and with `submit` the page's own button is pressed after. */
  let filling = false // a fill moves the focus along: no reason to move the list, or look at the step again
  const filled = new WeakSet() // the fields a fill filled
  function fill({ username, password, code, origin, allowActions = [], submit = false, view = submit }) {
    if (!at(origin)) return { result: 'moved' }
    let { pw, user, otp } = view ? thisStep(loginFields()) : loginFields()
    if (view) {
      if (user && !seen(user)) user = pw || otp ? null : user
      if ([pw, user, otp, ...((otp && digitBoxes(otp)) ?? [])].some((f) => f && !seen(f))) return { result: 'hidden' }
    }
    // The username too when it's outside the password's form: where it goes is checked as well.
    const targets = [...new Set([pw, user, otp].filter(Boolean))]
    if (!targets.length) return { result: 'no-form' }
    // Anything but this origin (another site, mailto:) needs the background's say-so.
    // javascript: sends nothing anywhere; the page's own script handles the form.
    const elsewhere = [...new Set(targets.flatMap(destinations))].filter((u) => !/^javascript:/i.test(u) && (!/^https?:/i.test(u) || new URL(u).origin !== location.origin))
    if (elsewhere.some((u) => !allowActions.includes(u))) return { needActions: elsewhere }
    if (otp && code == null) return { needCode: true }
    // A code step on its own, for a login without a code.
    const boxes = otp && digitBoxes(otp)
    if (!pw && !user && (!code || (boxes && code.length !== boxes.length))) return { result: 'no-code' }
    const digits = !boxes ? [[otp, code]] : code?.length === boxes.length ? boxes.map((b, i) => [b, code[i]]) : []
    filling = true
    for (const [el, value, mine] of [[user, username], [pw, password, true], ...digits]) {
      if (!el || !value) continue
      setValue(el, value, mine)
      filled.add(el)
    }
    filling = false
    if (submit) submitSoon(pw ?? otp ?? user, pw && password, pw ? null : boxes)
    return { result: 'filled' }
  }

  // ---------- Pressing the page's own button ----------

  /** A component's button shows the text put in the component. */
  const slotted = (b) => (b.querySelector?.('slot') && (componentOf(b)?.innerText ?? '').slice(0, 60)) || ''
  /** What its aria-labelledby points to: Amazon's Continue is a see-through input over a piece of text. */
  const named = (b) => labelsOf(b).map((l) => l.textContent).join(' ')
  /** That text shows where the button is and says it moves on, whatever a hidden value says. */
  const drawnUnder = (b) =>
    FIELDS.movesOn(named(b).trim()) &&
    labelsOf(b).some((l) => {
      const r = l.getBoundingClientRect()
      return shown(l) && stackAt(rootOf(l), r.left + r.width / 2, r.top + r.height / 2)[0] === b
    })
  /** What a button says: its text, its value, or its label. */
  const label = (b) => (b?.innerText || (b && slotted(b)) || b?.value || b?.getAttribute?.('aria-label') || b?.alt || b?.title || (b && named(b)) || '').trim().replace(/\s+/g, ' ')
  // Only buttons that say they move a sign-in on are pressed (lib/fields.js `movesOn`, its words in fourteen languages), in
  // a form too: a form whose button deletes, pays, saves or changes something (a password asked again before a
  // deletion, say) is filled at most, never sent.

  /** The control that submits what's in `field`: its form's first submit button the person can see, as Enter would
   *  press it, when it says it signs in or moves on; else a button after it that says it moves on (Google's Next, often a `div[role=button]` in no form),
   *  in the field's form first, then anywhere after it in the page. Never one that's hidden, covered or disabled, but
   *  with `waiting` (is there one at all?) one that's disabled counts too, as Apple's Continue is until the field has
   *  something in it: laid out is enough there, since clicks go through it, which `seen` takes for covered. */
  function submitFor(field, waiting = false) {
    const ok = (b) => (b.disabled || b.getAttribute('aria-disabled') === 'true' ? waiting && shown(b) : seen(b) || drawnUnder(b))
    const form = formOf(field)
    if (form) {
      const b = submits(form).find((b) => FIELDS.movesOn(label(b)) && ok(b))
      if (b) return b
    }
    const says = (b) => FIELDS.movesOn(label(b))
    for (const scope of [form, document]) {
      if (!scope) continue
      const b = all('button, [role=button], input[type=button], input[type=submit]', scope).find((b) => precedes(field, b) && says(b) && ok(b))
      if (b) return b
    }
    // Its form's only one, that's just an icon (Ubiquiti's arrow), on a page that signs in. Last: beside a button that
    // says so, even one that's still disabled, it's likelier to show the password.
    const [icon, more] = form ? submits(form) : []
    if (icon && !more && !label(icon) && forLogin(field) && ok(icon) && signsInHere(null) && !signsUpHere(null) && (waiting || submitFor(field, true) === icon)) return icon
    return null
  }

  /** Runs `press`, which may submit a form, and says whether that was held back: a form the page's own script hasn't taken
   *  over yet (a server's page that's still loading) would be sent by the browser itself, and with GET its password would
   *  be in the address, so in the history and the server's logs. `password`: what was filled, looked for by its value,
   *  since a component or a hidden field may be what sends it. */
  function heldBack(press, password) {
    const attr = (el, name) => (el ? Element.prototype.getAttribute.call(el, name) : null)
    const holding = (data) => [...data].filter(([, value]) => value === password).map(([name]) => name)
    /** The browser would send this one itself, in the address. (A `javascript:` form sends nothing.) */
    const inAddress = (e) =>
      !e.defaultPrevented &&
      !/^(post|dialog)$/i.test(attr(e.submitter, 'formmethod') ?? attr(e.target, 'method') ?? '') &&
      !/^\s*javascript:/i.test(attr(e.submitter, 'formaction') ?? attr(e.target, 'action') ?? '')
    let sent = null
    let held = false
    const see = (e) => (sent = e)
    // The last to hear of it, after the page's own listeners, which send it themselves if they're there.
    const hold = (e) => {
      if (!password || !inAddress(e) || !holding(new FormData(e.target)).length) return
      e.preventDefault()
      held = true
    }
    // One that a page's listener kept from getting there: the browser sends it once the event is over, without the password.
    const strip = (e) => {
      if (!password || !sent || sent.eventPhase || !inAddress(sent)) return
      for (const name of holding(e.formData)) e.formData.delete(name)
    }
    // (These events stay in the shadow root their form is in.)
    const roots = [window, ...shadowRoots()]
    const each = (how) => {
      for (const r of roots) {
        r[how]('submit', see, true)
        r[how]('submit', hold)
        r[how]('formdata', strip, true)
      }
    }
    each('addEventListener')
    try {
      press()
    } finally {
      each('removeEventListener')
    }
    return held
  }

  /** Press `field`'s button once the page has taken the values in (a script may enable it only then): tried for
   *  two seconds, and for ten more while the press is held back (`heldBack`), unless the person does something meanwhile.
   *  A form with no button of any kind is submitted as Enter would. Where it sends was checked by `fill`. A code's `boxes`
   *  get a second first, since many pages send it by themselves once the last one is filled. */
  function submitSoon(field, password, boxes) {
    let tries = 0
    let holds = 0
    let hands = false
    const byHand = (e) => (hands ||= e.isTrusted)
    const listen = (how) => ['pointerdown', 'keydown'].forEach((type) => window[how](type, byHand, true))
    const again = (press) => {
      if (!heldBack(press, password) || ++holds > 20) return listen('removeEventListener')
      if (holds === 1) listen('addEventListener')
      setTimeout(go, 500)
    }
    const go = () => {
      // (A page that takes over may empty its fields.)
      if (!field.isConnected || hands || (holds && !field.value) || boxes?.some((b) => !b.isConnected || !b.value)) return listen('removeEventListener')
      const b = submitFor(field)
      if (b) return again(() => b.click())
      if (++tries < 10) return setTimeout(go, 200)
      const form = formOf(field)
      if (form && !all('button, [role=button], input[type=submit], input[type=image], input[type=button]', form).length) again(() => form.requestSubmit())
    }
    setTimeout(go, boxes ? 1000 : 150)
  }

  /** New-password fields: marked as such, or a pair (new + confirm). */
  function newPasswordFields() {
    const every = passwords()
    const marked = every.filter((p) => p.autocomplete === 'new-password')
    if (marked.length) return marked
    for (const p of every) {
      const inForm = passwords(formOf(p) ?? document)
      // Never a change-password form's current password.
      if (inForm.length === 2 && !inForm.some((f) => /current-password/.test(f.autocomplete))) return inForm
    }
    return every.length === 1 && !/current-password/.test(every[0].autocomplete) ? every : []
  }

  /** A field that's clearly for a new password: marked so, or one of a form's
   *  new + confirm pair (not a change-password form's current one). */
  function signupField(f) {
    if (!(f instanceof HTMLInputElement) || f.type !== 'password' || !usable(f)) return false
    if (/new-password/.test(f.autocomplete)) return forNew(f)
    const form = formOf(f)
    const inForm = form ? passwords(form) : []
    return inForm.length === 2 && !inForm.some((p) => /current-password/.test(p.autocomplete))
  }

  const typed = (f) => f instanceof HTMLInputElement && TEXTY.includes(f.type) && usable(f) && !codeLike(f)
  /** What a field is called: `user[company]` is a company, whatever its id says. */
  const called = (f) => /\[(\w+)\]$/.exec(f.name)?.[1] ?? `${f.name} ${f.id}`
  /** Says it takes something else about the person: their name, a company, a phone number. */
  const saysOther = (f) => /(^|[\s-])(name|tel)$|organization|address|postal|country|bday/.test(f.autocomplete) || /(first|last|middle|given|family|full)[-_]?name|^name$|company|organi[sz]ation|phone|mobile|street|city|zip/i.test(called(f))
  /** Says it takes a username or an email address. */
  const saysName = (f) => f.type === 'email' || /username|email/.test(f.autocomplete) || (!saysOther(f) && /user|mail|login/i.test(called(f)))
  /** A field for the new account's username or email address: the one that goes with a form's new password, or one
   *  in that form that says it's for a username. */
  const signupName = (f) =>
    typed(f) && Boolean(formOf(f)) && passwords(formOf(f)).some((p) => signupField(p) && (saysName(f) || (f === usernameFor(p) && !saysOther(f))))
  const forEmail = (f) => f.type === 'email' || /mail/i.test(`${f.autocomplete} ${called(f)}`)
  /** One a made-up username is worth offering for: still empty, and not for an email address. */
  const wantsName = (f) => signupName(f) && !f.value && !forEmail(f)
  /** Where the new username `value` goes: the field the person is in, when it's one for it, else one that goes with the
   *  page's new password (an email address in an email field, else in the username's; a username never in an email
   *  field), else the page's only field that says it's for one. Never one of several: the popup says it found none. */
  const newNameField = (value) => {
    const f = focused()
    if (typed(f) && (signupName(f) || saysName(f))) return f
    const names = all('input').filter((i) => typed(i) && saysName(i))
    const pw = passwords().find(signupField)
    const address = value.includes('@')
    if (!pw) return names.length === 1 && (address || !forEmail(names[0])) ? names[0] : null
    // The nearest before it first, then in its form after it. In no form, not a login's above it, which ends with its own
    // password field. Not one to type the address again.
    const form = formOf(pw)
    const above = form ? null : passwords().filter((p) => precedes(p, pw)).pop()
    const own = names.filter((i) => formOf(i) === form && !(above && precedes(i, above)) && !/confirm|repeat|again|verif/i.test(called(i)))
    const near = [...own.filter((i) => precedes(i, pw)).reverse(), ...(form ? own.filter((i) => precedes(pw, i)) : [])]
    const kind = near.filter((i) => forEmail(i) === address)
    const other = address ? (near[0] ?? usernameFor(pw)) : usernameFor(pw)
    const fits = other && typed(other) && !saysOther(other) && (address || !forEmail(other)) && !(above && precedes(other, above))
    return kind.find((i) => /username/.test(i.autocomplete)) ?? kind[0] ?? (fits ? other : null)
  }

  // ---------- Cards, identities and addresses (lib/fields.js) ----------

  /** Seen, not just laid out: no field that's transparent or nearly, hidden by style, tiny, in tiny or see-through
   *  text or text the colour of what's behind it, clipped away by what holds it, outside its own form's box, or
   *  mostly out of the window now or covered by something that takes clicks, which a page could use to collect more than the person
   *  sees going in. So a field further down the page fills only once it's scrolled into view. In a frame it must show
   *  within the frame's view, and the frame itself is held to the same, where the field is, in its parent and up to
   *  the top: these frames have the page's own origin, so their parents can be read, and a frame whose parent can't
   *  be (one inside another site's frame) fills nothing, but for a company's sign-in, whose parent is its own page, and
   *  a payment provider's, which the page's own content script checks from outside (`cardFrames`). */
  function seen(el) {
    let r = el.getBoundingClientRect()
    if (!inView(el, r)) return false
    for (let w = el.ownerDocument.defaultView; w !== w.top; w = w.parent) {
      let frame = null
      try {
        frame = w.frameElement
      } catch {}
      if (!frame) return FRAMED || PAYS
      r = inFrame(frame, r, w.innerWidth, w.innerHeight)
      if (!r) return false
    }
    return true
  }
  /** Where `r`, a box in the view (`width` by `height`) of the page in `frame`, shows in the page around it, or null when
   *  the person can't see it there. */
  function inFrame(frame, r, width, height) {
    // The frame's content box, where its page is drawn, which must be drawn at its own size: not scaled down by a
    // transform or zoom, which would shrink its fields past what's measured inside it.
    const f = frame.getBoundingClientRect()
    const cs = frame.ownerDocument.defaultView.getComputedStyle(frame)
    const px = (p) => parseFloat(cs[p]) || 0
    const [cl, ct] = [f.left + px('borderLeftWidth') + px('paddingLeft'), f.top + px('borderTopWidth') + px('paddingTop')]
    const [cr, cb] = [f.right - px('borderRightWidth') - px('paddingRight'), f.bottom - px('borderBottomWidth') - px('paddingBottom')]
    if (Math.abs(cr - cl - width) > 2 || Math.abs(cb - ct - height) > 2) return null
    // Nor flipped, rotated or skewed by it or what holds it, which keeps the box's size but draws the fields
    // elsewhere in it than the checks below look.
    for (let a = frame; a; a = drawnIn(a)) {
      const st = frame.ownerDocument.defaultView.getComputedStyle(a)
      const m = new DOMMatrix(st.transform === 'none' ? undefined : st.transform)
      if (m.a <= 0 || m.d <= 0 || m.b !== 0 || m.c !== 0 || (st.rotate && st.rotate !== 'none') || /-/.test(st.scale ?? '')) return null
    }
    // The field's box as the parent lays it out, cut to that content box: at least 8px of it must show there, so a
    // frame clipped, covered or cut short just where the field is (or a speck of a frame) doesn't pass.
    const [left, top, right, bottom] = [Math.max(r.left + cl, cl), Math.max(r.top + ct, ct), Math.min(r.right + cl, cr), Math.min(r.bottom + ct, cb)]
    if (right - left < 8 || bottom - top < 8) return null
    const box = { left, top, right, bottom, width: right - left, height: bottom - top }
    return inView(frame, box) ? box : null
  }
  /** `seen` within the element's own document, for the box `r` (the element's, or a field's within a frame). */
  function inView(el, r) {
    const d = el.ownerDocument
    const w = d.defaultView
    if (r.width < 8 || r.height < 8 || w.getComputedStyle(el).visibility === 'hidden') return false
    if (!(el.checkVisibility?.({ opacityProperty: true, visibilityProperty: true, contentVisibilityAuto: true }) ?? true)) return false
    const doc = d.documentElement
    const hides = (o) => o === 'hidden' || o === 'clip'
    // 9 points across it, for the cover check below: one out of the window as it shows now counts as covered.
    const points = [0.25, 0.5, 0.75].flatMap((fx) => [0.25, 0.5, 0.75].map((fy) => [r.left + r.width * fx, r.top + r.height * fy]))
    const out = ([x, y]) => x < 0 || y < 0 || x >= w.innerWidth || y >= w.innerHeight
    // Text drawn in a (nearly) transparent colour can't be read going in. Not a frame's: its own page draws its text.
    const alpha = (c) => {
      if (!c || c === 'transparent') return 0
      const m = /^rgba\(/.test(c) ? /,\s*([^,]+?)(%?)\)$/.exec(c) : /\/\s*([^/]+?)(%?)\)$/.exec(c)
      return m ? Number(m[1]) / (m[2] ? 100 : 1) : 1
    }
    const clear = (c) => !(alpha(c) >= 0.1) // NaN too: an alpha of `none` draws nothing
    const own = w.getComputedStyle(el)
    if (el.localName !== 'iframe') {
      if (clear(own.color) || (own.webkitTextFillColor && clear(own.webkitTextFillColor))) return false
      // Nor text too small to read: its size as drawn, a transform's scale (the smaller way, if squashed) included.
      const box = el.getBoundingClientRect()
      const drawn = Math.min(el.offsetHeight ? box.height / el.offsetHeight : 1, el.offsetWidth ? box.width / el.offsetWidth : 1)
      if (parseFloat(own.fontSize) * drawn < 6) return false
      // Nor text the colour of what's behind it, or nearly. (A colour that can't be read here isn't held against it.)
      const ink = colour(own.webkitTextFillColor || own.color)
      const backs = ink && backdrop(el, box)
      if (backs === false || backs?.some((back) => FIELDS.contrast(FIELDS.over(ink, back), back) < 1.5)) return false
    }
    // Inside its own form's box: not moved far away from the form it sits in (a field 20000px below it, say).
    // (A field joined to a form from elsewhere with form="…" isn't inside its box, and isn't held to it.)
    const form = formOf(el)
    const box = form && holds(form, el) && form.getBoundingClientRect()
    if (box?.width && box.height && (r.right <= box.left || r.left >= box.right || r.bottom <= box.top || r.top >= box.bottom)) return false
    let opacity = 1
    for (let a = el; a && a !== doc; a = drawnIn(a)) {
      const cs = w.getComputedStyle(a)
      opacity *= Number(cs.opacity)
      // A filter's opacity() fades as the property does. Any mask counts as hiding it: what one leaves drawn (its
      // mode, size, stops) is past telling here, so a panel with a fading edge doesn't fill either.
      for (const [, n, pct] of (cs.filter ?? '').matchAll(/opacity\(([^)%]+)(%?)\)/g)) opacity *= Number(n) / (pct ? 100 : 1)
      const mask = [cs.maskImage || cs.webkitMaskImage, cs.webkitMaskBoxImage].some((m) => m && m !== 'none')
      if (opacity < 0.1 || mask || cs.clipPath !== 'none' || (cs.clip && cs.clip !== 'auto')) return false
      // Clipped away by a box that hides what overflows it (one that scrolls lets the person get there; the
      // body's overflow is usually the window's, which the check above covers).
      if (a !== el && a !== d.body && cs.display !== 'contents' && (hides(cs.overflowX) || hides(cs.overflowY))) {
        const b = a.getBoundingClientRect()
        if (Math.min(r.right, b.right) - Math.max(r.left, b.left) < 8 || Math.min(r.bottom, b.bottom) - Math.max(r.top, b.top) < 8) return false
      }
    }
    // In view and not covered: of the 9 points across it, at most half are out of the window or have something drawn
    // over the field there. Only its own labels may sit over it (a floating label), and only where they paint nothing
    // (no background, border, shadow or image, nor one of their own pieces that does).
    const labels = labelsOf(el)
    const paints = (a) =>
      /^(img|svg|canvas|video|picture|object|embed|iframe)$/.test(a.localName) ||
      [undefined, '::before', '::after'].some((p) => {
        const cs = w.getComputedStyle(a, p)
        const border = ['Top', 'Right', 'Bottom', 'Left'].some((s) => parseFloat(cs[`border${s}Width`]) > 0 && !clear(cs[`border${s}Color`]))
        return !clear(cs.backgroundColor) || cs.backgroundImage !== 'none' || (p === undefined && (border || cs.boxShadow !== 'none' || (cs.backdropFilter ?? 'none') !== 'none'))
      })
    let covered = points.filter(out).length
    for (const [x, y] of points.filter((pt) => !out(pt))) {
      for (const a of stackAt(d, x, y)) {
        if (a === el || el.contains(a)) break // (a list box's option is drawn over it)
        // The picker over the form (and only there): Plaintext's own, which a fill from it goes under.
        if (a === ownUi && inBox(ownUiBox?.(), x, y)) continue
        if (!labels.some((l) => drawnWithin(l, a)) || paints(a)) {
          covered++
          break
        }
      }
    }
    return covered * 2 <= points.length
  }
  /** A computed colour as [r, g, b, a], whatever its colour space (a canvas converts what isn't rgb()), or null. */
  let pen = null
  function colour(c) {
    const quick = FIELDS.rgba(c)
    if (quick) return quick
    try {
      pen ??= Object.assign(document.createElement('canvas'), { width: 1, height: 1 }).getContext('2d', { willReadFrequently: true })
      pen.clearRect(0, 0, 1, 1)
      pen.fillStyle = '#010203'
      pen.fillStyle = c
      if (pen.fillStyle === '#010203') return null // not a colour the canvas knows
      pen.fillRect(0, 0, 1, 1)
      const [r, g, b, a] = pen.getImageData(0, 0, 1, 1).data
      return [r, g, b, a / 255]
    } catch {
      return null
    }
  }
  /** The opaque colours that may be behind `el`'s text: its own background over those drawn below it where it is
   *  (in its box `r`, its middle or another point of it in the window), composited up from the first opaque one, or
   *  the page's canvas; one for each colour a gradient among them may draw there (false when that's more than 64).
   *  An image (or a colour that can't be read) is past telling, so then null. */
  function backdrop(el, r) {
    const d = el.ownerDocument
    const w = d.defaultView
    const at = [[0.5, 0.5], [0.25, 0.25], [0.75, 0.75], [0.25, 0.75], [0.75, 0.25]].map(([fx, fy]) => [r.left + r.width * fx, r.top + r.height * fy]).find(([x, y]) => x >= 0 && y >= 0 && x < w.innerWidth && y < w.innerHeight)
    const stack = at ? stackAt(d, ...at) : []
    const below = stack.includes(el) ? stack.slice(stack.indexOf(el)) : [el]
    // Each layer, top first, as the colours it may draw there: a gradient may draw any of its colours (and where it's
    // sized smaller than its box, none of them).
    const layers = []
    let solid = false
    for (const a of below) {
      const cs = w.getComputedStyle(a)
      const image = cs.backgroundImage
      const c = colour(cs.backgroundColor)
      if (!c) return null
      if (image !== 'none') {
        if (/url\(|image-set|element\(|paint\(|cross-fade/.test(image)) return null
        const stops = [...image.matchAll(/(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\([^()]*\)|transparent/g)].map((m) => colour(m[0]))
        if (!stops.length || stops.some((x) => !x)) return null
        const each = [...new Map(stops.map((x) => [x.join(), x])).values()]
        layers.push(/^auto( auto)?$/.test(cs.backgroundSize) ? each : [...each, [0, 0, 0, 0]])
      }
      if (c[3] > 0) layers.push([c])
      if (c[3] >= 1) {
        solid = true
        break
      }
    }
    // The page around a provider's frame shows through it, and what that draws can't be read from here.
    if (PAYS && !solid) return null
    // The canvas is dark where the page asks for a dark colour scheme (by CSS or its <meta>) and the person prefers
    // dark, or the page has only a dark one.
    const css = w.getComputedStyle(d.documentElement).colorScheme
    const scheme = css && css !== 'normal' ? css : (d.querySelector('meta[name="color-scheme" i]')?.content ?? '')
    const dark = /dark/.test(scheme) && (!/light/.test(scheme) || w.matchMedia('(prefers-color-scheme: dark)').matches)
    // Every combination of the layers' colours; more than 64 is a page making it hard to tell, so the field isn't seen.
    const backs = layers.reduceRight((unders, tops) => (unders.length * tops.length > 64 ? [] : unders.flatMap((u) => tops.map((t) => FIELDS.over(t, u)))), [dark ? [18, 18, 18, 1] : [255, 255, 255, 1]])
    return backs.length ? backs : false
  }
  function describe(el) {
    const label = labelsOf(el).map((l) => l.textContent).join(' ') || el.getAttribute('aria-label') || ''
    return { tag: el.localName, type: el.localName === 'input' ? el.type : undefined, autocomplete: el.getAttribute('autocomplete') ?? '', name: el.name, id: el.id, label: label.trim().slice(0, 100), placeholder: el.placeholder ?? '', maxLength: el.maxLength }
  }
  /** What a card's or an identity's fill puts in a field, or null. In a password box, only a card's security code, in a
   *  form that takes the card's number (a bank's "security code" may be its password) or a payment provider's frame. */
  function tokenOf(el) {
    const d = describe(el)
    if (d.type !== 'password') return FIELDS.classify(d)
    const code = FIELDS.classify({ ...d, type: 'text' }) === 'cc-csc' && (PAYS || all('input', formOf(el) ?? document).some((i) => FIELDS.classify(describe(i)) === 'cc-number'))
    return code ? 'cc-csc' : null
  }
  /** The page's fields for `kind` ('card' or 'identity'), each with its token: only those of the form the person is
   *  in (the focused field's, even one with none of them, a search box's say), or with no field focused, of the only
   *  form that has any, so a page can't
   *  have a fill reach another form than the one in front of the person. Fields in no form count as one form.
   *  `here`: the field the person is in, where the focus doesn't say (it's in the picker). With `kind` 'holder', the
   *  fields for the name and address of a card's holder, in `form` when that's known. */
  function profileFields(kind, here = focused(), form) {
    const fields = all('input, select, textarea')
      .filter((el) => !el.disabled && !el.readOnly && seen(el) && !(el.localName === 'input' && codeLike(el)))
      .map((el) => [el, tokenOf(el)])
      .filter(([el, t]) => t && (kind === 'holder' ? FIELDS.billing(t, describe(el)) : FIELDS.KIND[t] === kind))
    if (form !== undefined) return fields.filter(([el]) => formOf(el) === form)
    // A focused button or box to tick isn't where the person types, so it doesn't choose the form.
    const typing = here?.matches?.('input:not([type=button], [type=submit], [type=reset], [type=image], [type=checkbox], [type=radio], [type=file], [type=range], [type=color]), select, textarea')
    const forms = new Set(fields.map(([el]) => formOf(el)))
    const its = typing ? formOf(here) : forms.size === 1 ? [...forms][0] : undefined
    return fields.filter(([el]) => formOf(el) === its)
  }
  /** Those for the holder's name and address that go with a card's `own` fields: the same form's, or where the page has none
   *  of the card's (an address step), those of the form the person is in. */
  const holderFields = (own, here) => profileFields('holder', here, own.length ? formOf(own[0][0]) : undefined)
  const setters = new Map([HTMLInputElement, HTMLSelectElement, HTMLTextAreaElement].map((C) => [C.prototype, Object.getOwnPropertyDescriptor(C.prototype, 'value').set]))
  function setAny(el, value) {
    const was = filling
    filling = true
    el.focus()
    filling = was
    const set = setters.get(Object.getPrototypeOf(el))
    if (set) set.call(el, value)
    else el.value = value
    el.dispatchEvent(new Event('input', { bubbles: true, composed: true }))
    el.dispatchEvent(new Event('change', { bubbles: true }))
  }

  /** `values` as `fields` take them: beside a city's or a postcode's own field, a box for the address is for the street. */
  const around = (fields, values) => (values.city && fields.some(([, token]) => token === 'address-level2' || token === 'postal-code') ? { ...values, full: '' } : values)
  /** What a fill put in each field, `value`, and what it held before the first, `was`: another item picked next may
   *  replace or empty that, unlike what the person typed (unless a fill put the very same there). */
  const held = new WeakMap()
  /** Fill the holder's name and address into `fields` (lib/fields.js `holder` says which), and `own`, the
   *  card's fields as `putAll` takes them; how many it filled. `only`: whether a field may be filled. */
  function fillHolder(fields, values, own = [], only = () => true) {
    values = around(fields, values)
    const each = FIELDS.holder(fields.map(([el, token]) => ({ el, token, text: FIELDS.value(token, values, describe(el)), had: el.value, ours: held.get(el)?.value, list: el.localName === 'select' })))
    // The card's own go in again only in the page itself: a frame doesn't see the page's Pay button pressed.
    return putAll(TOP && own.length ? ['holder', 'card'] : ['holder'], [...each, ...own], values, (f) => only(f) && (FIELDS.KIND[f[1]] === 'card' || FIELDS.along(f[1], each)), fields.map(([el]) => el))
  }
  let settling // ends the last `putAll`, for another that takes these fields
  /** Put `each` (`{ el, token, text, had }`, no text to empty it) in, and see it through while the page takes it in; how
   *  many went in at once.
   *  Another country may have the page draw its address form anew (Apple's checkout asks its server first, which can take
   *  seconds): that loses the address, and one put in meanwhile can make Apple's lose the card too. So it goes in once the
   *  form is drawn anew, or in a moment where it isn't. Then, until 15 seconds go by with nothing to do, or the person
   *  edits a field or presses a button, the fields of `kinds` in that form that `fits` and are empty (or have a menu that
   *  came later) get their `values`, each at most 3 times: a page that keeps emptying one means it.
   *  `taken`: fields that are this fill's though it has nothing for them, so an earlier fill puts nothing there any more.
   *  ponytail: a page that replaces the whole <form> gets no second go; find the new one if a site needs it. */
  function putAll(kinds, each, values, fits, taken = []) {
    settling?.([...taken, ...each.map(({ el }) => el)])
    if (!each.length) return 0
    const form = formOf(each[0].el)
    const turns = each.some(({ el, token, text }) => token.startsWith('country') && ![null, el.value].includes(goal(el, token, text)))
    let late = turns ? each.filter(({ token }) => FIELDS.place(token) && !token.startsWith('country')) : []
    let n = 0
    for (const x of each) {
      if (!late.includes(x) && put(x.el, x.token, x.text)) n++
    }
    const times = {}
    let wait = 5
    let left = 60
    const timer = setInterval(() => {
      if (!left--) return stop()
      if (wait-- > 0 && late.length && late.every(({ el }) => el.isConnected)) return
      const fields = kinds.flatMap((kind) => profileFields(kind, null, form))
      const v = around(fields, values)
      const was = focused()
      let went = false
      for (const [el, token] of fields.filter(fits)) {
        const text = FIELDS.value(token, v, describe(el))
        const old = late.some((x) => x.token === token && x.had === el.value)
        if (!(text || old) || token.startsWith('country') || times[token] === 3) continue
        if (el.localName === 'select' ? goal(el, token, text) === el.value : el.value && !old) continue
        if (!put(el, token, text)) continue
        times[token] = (times[token] ?? 0) + 1
        went = true
      }
      late = []
      if (!went) return
      left = 60
      if (was?.isConnected) was.focus()
    }, 250)
    // What still waits goes in now, but for the fields `next`, those of a fill that comes after (an identity, then a card).
    const rush = (next = []) => {
      const was = focused()
      const now = late.filter(({ el, had }) => !next.includes(el) && seen(el) && el.value === had)
      for (const { el, token, text } of now) put(el, token, text)
      if (now.length && was?.isConnected) was.focus()
    }
    const stop = (e) => {
      if (e && (!e.isTrusted || (e.type === 'click' && !closestTo(target(e), 'button, input[type=submit], input[type=button], input[type=image], a, [role=button]')))) return
      // What still waits isn't dropped because the person typed in a field that isn't of the fill (an email, say), and
      // a button takes it along.
      if (e?.type === 'input' && late.length && !each.some(({ el }) => el === target(e))) return
      if (e && e.type !== 'input') rush()
      late = []
      clearInterval(timer)
      for (const type of ['input', 'click', 'submit']) removeEventListener(type, stop, true)
    }
    for (const type of ['input', 'click', 'submit']) addEventListener(type, stop, true)
    settling = (next) => {
      rush(next)
      stop()
    }
    return n
  }
  /** What `text` makes a field's value: in a menu its option's. With no text a field is emptied, but a menu or a country
   *  goes back to what the page had chosen before the first fill, as does a menu with no option for the text that still
   *  holds what a fill put there. Null for a menu left as it is. */
  function goal(el, token, text) {
    const menu = el.localName === 'select'
    if (!text && held.has(el) && (menu || token.startsWith('country'))) return held.get(el).was
    if (!menu) return text
    const option = el.options[FIELDS.option(token, text, [...el.options].map((o) => ({ value: o.value, text: o.text })))]
    return option?.value ?? (held.get(el)?.value === el.value ? held.get(el).was : null)
  }
  /** Put `text` in a field as `goal` has it; false for a menu left as it is. A country that's there already is
   *  left alone: told of it again, Apple's checkout goes back to its own. */
  function put(el, token, text) {
    const value = goal(el, token, text)
    if (value === null) return false
    const before = el.value
    const last = held.get(el)
    if (!token.startsWith('country') || before !== value) setAny(el, value)
    held.set(el, { value: el.value, was: last?.value === before ? last.was : before })
    return true
  }

  /** Whether the card `picked` (its name) in the page's own list may fill. Where the browser can't tell that list
   *  whether something is drawn over it (picker.js `seen`: Firefox, Safari), a page could have tricked the click, so
   *  the browser's own dialog asks first: a page can't cover it, read it or answer it. */
  const sure = (picked) => 'isVisible' in IntersectionObserverEntry.prototype || confirm(say('cardAsk', `Fill ${picked}?`, [picked]))

  /** Fill a card's or an identity's fields, and around a card's its holder's name and address. A card's go only into a secure page (https, or this computer). `picked`: the
   *  card's name, when it was picked in the page's own list (the top frame's). `only`: in a payment provider's frame,
   *  the fields the page around it says are seen. */
  function fillForm({ kind, values, origin, picked, only }) {
    if (!at(origin)) return { result: 'moved' }
    if (kind === 'card' && !isSecureContext) return { result: 'insecure' }
    if (picked && !sure(picked)) return { result: 'no' }
    const here = picked ? offer?.field : undefined
    const shown = ([, token]) => !only || only.includes(token)
    const own = profileFields(kind, here)
    const v = around(own, values)
    const each = FIELDS.changes(own.filter(shown).map(([el, token]) => ({ el, token, text: FIELDS.value(token, v, describe(el)), had: el.value, ours: held.get(el)?.value })))
    const n = kind === 'card' ? fillHolder(holderFields(own, here).filter(shown), values, each, shown) : putAll([kind], each, v, shown, own.filter(([, token]) => FIELDS.along(token, each)).map(([el]) => el))
    return { result: n ? 'filled' : 'no-form' }
  }

  // A payment provider's frames in this page. Only the page sees where a frame is drawn, and only the frame sees its
  // fields, so the frame posts a nonce of the background's to the page: the browser says which window and origin a
  // message came from, whatever the page's own scripts do. (The first with a nonce counts: a page can read one and post
  // it again.)
  const posted = new Map()
  const posts = (origin) => FIELDS.PAYS.includes(origin) || (TOP && FIELDS.around(location.href, origin))
  if (!PAYS) addEventListener('message', (e) => typeof e.data?.plaintext === 'string' && posts(e.origin) && !posted.has(e.data.plaintext) && posted.set(e.data.plaintext, e), true)
  const boxOf = (el) => {
    const { left, top, right, bottom } = el.getBoundingClientRect()
    return { left, top, right, bottom }
  }
  /** Those of `frames` (lib/tabs.js `cardFrames`) that are in this page with fields the person can see, each as `el`,
   *  its iframe here, and `fields`, those seen, with their boxes in this page. `sent`: the nonce its iframe's own page
   *  posts here, and that page's origin. Some may be in another frame: nothing more after a moment, and those that came
   *  are all there are here. */
  async function placed(frames) {
    const iframes = all('iframe')
    const came = () => frames.filter((f) => posted.has(f.sent.nonce)).length
    for (let i = 0, still = 0, n = came(); iframes.length && i < 40 && n < frames.length && !(n && still > 6); i++) {
      await new Promise((r) => setTimeout(r, 25))
      still = came() === n ? still + 1 : 0
      n = came()
    }
    const out = Object.assign([], { came: came() })
    for (const f of frames) {
      const from = posted.get(f.sent.nonce)
      const el = from?.origin === f.sent.origin && iframes.find((i) => i.contentWindow === from.source)
      const fields = el ? f.fields.map((x) => ({ token: x.token, box: inFrame(el, x.box, f.width, f.height) })).filter((x) => x.box) : []
      if (fields.length) out.push({ ...f, el, fields })
    }
    for (const f of frames) posted.delete(f.sent.nonce)
    return out
  }
  /** The providers' `frames` in this frame, which is right in the page: where each and its fields show here, for the page
   *  to check the same way, whose window gets this frame's own `nonce`. */
  async function framesWithin({ frames, nonce, page }) {
    if (TOP || DEEP) return null
    const forms = all('form')
    const here = await placed(frames)
    const within = here.map(({ el, nonce, fields }) => {
      const { left, top } = el.getBoundingClientRect()
      return { nonce, fields, form: forms.indexOf(closestTo(el, 'form')), focused: el === focused(), left: left + el.clientLeft, top: top + el.clientTop }
    })
    if (nonce && within.length) window.parent.postMessage({ plaintext: nonce }, page)
    return { within, came: here.came, width: innerWidth, height: innerHeight }
  }
  /** Which of the providers' `frames` (lib/tabs.js `cardFrames`) take the card: those with fields the person can see,
   *  of one provider and one form of the page. The form is the one `here` is in (the frame the card was picked in, by
   *  its nonce) or the focused frame, else the only one with a card's number. Gives `take`, each with the fields that
   *  are seen, and fills the `holder`'s name and address where that form asks for them outside the frames: the page itself
   *  gets no more of the card than that. `own` instead, when none of them shows or the page has a card form of its own: the
   *  card goes there. */
  async function cardFrames({ origin, frames, here, picked, holder }) {
    if (!at(origin)) return { result: 'moved' }
    if (picked && !sure(picked)) return { result: 'no' }
    const shown = (await placed(frames)).map((f) => ({ ...f, tokens: f.fields.map((x) => x.token), form: closestTo(f.el, 'form') }))
    const beside = (a) => shown.filter((f) => f.form === a.form && f.origin === a.origin && f.group === a.group)
    let a = shown.find((f) => (here ? f.nonce === here : f.el === focused() && f.focused !== false))
    if (!a && !here) {
      if (!shown.some((f) => f.tokens.some((t) => FIELDS.KIND[t] === 'card')) || profileFields('card').some(([, t]) => t === 'cc-number')) return { result: 'own' }
      const numbers = shown.filter((f) => f.tokens.includes('cc-number'))
      if (numbers.length && numbers.every((f) => beside(numbers[0]).includes(f))) a = numbers[0]
    }
    if (!a) return { result: 'no-form' }
    if (holder) fillHolder(profileFields('holder', null, a.form), holder)
    for (const el of all('input')) {
      const token = holder?.name && formOf(el) === a.form && usable(el) && seen(el) ? tokenOf(el) : null
      if (/^cc-(given-|family-)?name$/.test(token)) setAny(el, FIELDS.value(token, holder))
    }
    return { take: beside(a).map(({ nonce, tokens }) => ({ nonce, tokens })) }
  }

  chrome.runtime.onMessage.addListener((msg, sender, reply) => {
    if (sender.id !== chrome.runtime.id || sender.tab) return false
    if (msg.action === 'fill') reply(fill(msg))
    if (msg.action === 'fillForm') reply(fillForm(msg))
    if (TOP && msg.action === 'cardFrames') {
      cardFrames(msg).then(reply)
      return true
    }
    if (msg.action === 'framesWithin') {
      framesWithin(msg).then(reply)
      return true
    }
    if (PAYS && msg.action === 'cardFrame') {
      const own = profileFields('card')
      const fields = [...own, ...holderFields(own)].map(([el, token]) => ({ token, box: boxOf(el) }))
      if (msg.nonce && fields.length) for (const origin of msg.to) window.parent.postMessage({ plaintext: msg.nonce }, origin)
      reply({ fields, deep: DEEP, width: innerWidth, height: innerHeight })
    }
    // Which kinds of item this page has fields for, so the popup offers to fill them.
    // A card's number, or two fields of an identity's (a login's email field alone isn't an address form).
    if (msg.action === 'formKinds') {
      const card = isSecureContext && profileFields('card').some(([, t]) => t === 'cc-number')
      const identity = new Set(profileFields('identity').map(([, t]) => t)).size >= 2
      reply([card && 'card', identity && 'identity'].filter(Boolean))
    }
    if (TOP && msg.action === 'signupField') reply(signupField(focused()) || (wantsName(focused()) && 'username'))
    if (TOP && msg.action === 'fillNewUser') {
      const f = newNameField(msg.username)
      if (f) setValue(f, msg.username)
      reply(f ? 'filled' : 'no-form')
    }
    if (TOP && msg.action === 'fillNew') {
      const fields = newPasswordFields()
      for (const f of fields) setValue(f, msg.password, true)
      // Who the new login is for, if the page has it already, so it can be offered for saving now.
      reply({ result: fields.length ? 'filled' : 'no-form', username: fields.length ? (usernameFor(fields[0])?.value ?? '') : '' })
    }
    return false
  })

  // The rest is the top frame's, and its own origin's frames', and a company's sign-in's, and for its card fields a
  // payment provider's: other frames only fill.
  if (!TOP && !OWN && !FRAMED && !PAYS) return

  // ---------- Noticing a submitted login ----------

  const SUBMITS = /log\s?in|sign\s?(in|up|on)|continue|next|submit|register|create|join|save/i
  let lastSent = ''
  function submitted(scope) {
    if (PAYS) return
    const filled = passwords(scope ?? document).filter((p) => p.value)
    if (!filled.length) return
    // Sign-up and change forms: the new password (the marked one, or the last).
    const pw = filled.find((p) => p.autocomplete === 'new-password') ?? filled[filled.length - 1]
    const username = usernameFor(pw)?.value ?? ''
    // `typed`: the person's own (or Plaintext's), so it may update a saved login; a new one is only ever saved.
    const typed = made.get(pw) === pw.value && !edits.get(pw)
    const key = `${username}\n${pw.value}\n${typed}`
    if (key === lastSent) return
    lastSent = key
    ask({ action: 'submitted', username, password: pw.value, typed })
  }
  document.addEventListener('submit', (e) => e.isTrusted && submitted(e.target), true)
  document.addEventListener(
    'click',
    (e) => {
      const b = e.isTrusted && closestTo(target(e), 'button, input[type=submit], input[type=button], [role=button]')
      if (!b) return
      // In a form, its submit button; elsewhere (script-driven sign-ins, in a form with no such button too) one that
      // says so.
      const form = formOf(b) ?? closestTo(b, 'form')
      const scripted = !form || !controls(form).some((c) => /^(submit|image)$/.test(c.type))
      if (scripted ? SUBMITS.test(label(b)) : b.type === 'submit') submitted(form ?? document)
    },
    true,
  )
  // The person's own clicks on a site's "Sign in with Google", and on an account in an account chooser after one
  // (Google's lists each as `data-identifier`): remembered locally, so the picker can offer the same way in next time.
  document.addEventListener(
    'click',
    (e) => {
      if (!e.isTrusted) return
      const g = closestTo(target(e), 'a, button, [role=button], [role=link]')
      if (g && wayOf(g) === 'Google') return ask({ action: 'googleClicked' })
      // Signing out, or switching accounts: nothing signs in by itself on this site in this tab for a while.
      if (g && /^(sign ?out|log ?out|log ?off|use another account|switch accounts?|add (another )?account)\b/i.test(label(g))) return ask({ action: 'signedOut' })
      const a = closestTo(target(e), '[data-identifier]')
      if (a && EMAIL.test(a.dataset.identifier)) ask({ action: 'googleAccount', email: a.dataset.identifier })
    },
    true,
  )
  document.addEventListener('keydown', (e) => e.isTrusted && e.key === 'Enter' && target(e)?.type === 'password' && submitted(formOf(target(e)) ?? document), true)

  // ---------- Plaintext's own bits of UI ----------

  const host = document.createElement('plaintext-ui')
  for (const [k, v] of Object.entries({ all: 'initial', position: 'fixed', 'z-index': '2147483647', top: '0', left: '0', width: '0', height: '0', opacity: '1', visibility: 'visible', display: 'block' })) {
    host.style.setProperty(k, v, 'important')
  }
  const root = host.attachShadow({ mode: 'closed' })
  ownUi = host
  const style = document.createElement('style')
  style.textContent = `
    :host { color-scheme: light dark; }
    .toast { position: fixed; top: 16px; right: 16px; width: 320px; box-sizing: border-box; padding: 14px 16px; border-radius: 12px;
      font: 14px/1.4 system-ui, -apple-system, "Segoe UI", Roboto, sans-serif; background: #fbfbf8; color: #1b1b19;
      border: 1px solid #e4e3dc; box-shadow: 0 8px 30px rgba(0,0,0,.18); }
    .toast p { margin: 0; }
    .toast .muted { color: #6b6a63; font-size: 13px; margin-top: 2px; }
    .row { display: flex; justify-content: flex-end; gap: 8px; margin-top: 12px; }
    button.primary { background: #1f7a4d; border-color: #1f7a4d; color: #fff; }
    button { font: inherit; border-radius: 8px; padding: 6px 14px; min-height: 32px; cursor: pointer; border: 1px solid #e4e3dc; background: #f3f2ec; color: #1b1b19; }
    .mark { position: fixed; width: 22px; height: 22px; padding: 0; min-height: 0; border: 0; border-radius: 6px; background: #1f7a4d; color: #fff; display: grid; place-items: center; }
    .mark svg { width: 14px; height: 14px; }
    .picker { position: fixed; inset: auto; margin: 0; padding: 0; border: 0; background: transparent; overflow: visible; width: 364px; height: 0; }
    .picker iframe { display: block; width: 100%; height: 100%; border: 0; background: transparent; color-scheme: light dark; }
    @media (prefers-color-scheme: dark) {
      .toast { background: #191917; color: #ecebe5; border-color: #282825; }
      button { background: #1d1d1b; color: #ecebe5; border-color: #282825; } .mark { background: #4cc38a; color: #0d1f16; }
      button.primary { background: #4cc38a; border-color: #4cc38a; color: #0d1f16; } .toast .muted { color: #9b9a92; }
    }`
  root.append(style)
  const attach = () => host.isConnected || PAGE.document.documentElement.append(host)
  /** `el`'s box in the page: in a frame of the page's own, cut to what the frame shows. */
  function inPage(el) {
    let r = el.getBoundingClientRect()
    for (const w of OWN ? WINDOWS.slice(0, -1) : []) {
      const frame = w.frameElement
      if (!frame) break
      const b = frame.getBoundingClientRect()
      const cut = (v, from, to) => Math.min(Math.max(v, from), to)
      const [x, y] = [b.left + frame.clientLeft, b.top + frame.clientTop]
      r = { left: cut(r.left + x, b.left, b.right), right: cut(r.right + x, b.left, b.right), top: cut(r.top + y, b.top, b.bottom), bottom: cut(r.bottom + y, b.top, b.bottom) }
    }
    return r
  }

  let toastEl = null
  function closeToast() {
    toastEl?.remove()
    toastEl = null
  }
  /** A message in the browser's language (_locales, written by tools/i18n.py MESSAGES: a content script can't load
   *  the pages' catalogs, so it doesn't follow the language chosen in Settings), or the English. */
  const say = (name, en, subs) => globalThis.chrome?.i18n?.getMessage(name, subs) || en
  /** A note in the page's top right corner: `text`, a smaller `sub` line, and buttons `[label, onClick, primary]`
   *  (Close when none), each acting only on a real click. */
  function note(text, buttons = [[say('close', 'Close'), closeToast]], sub = '') {
    closeToast()
    attach()
    toastEl = document.createElement('div')
    toastEl.className = 'toast'
    toastEl.setAttribute('role', 'status')
    const p = document.createElement('p')
    p.textContent = text
    toastEl.append(p)
    if (sub) {
      const q = document.createElement('p')
      q.className = 'muted'
      q.textContent = sub
      toastEl.append(q)
    }
    const row = document.createElement('div')
    row.className = 'row'
    for (const [label, act, primary] of buttons) {
      const b = document.createElement('button')
      b.textContent = label
      if (primary) b.className = 'primary'
      b.addEventListener('click', (e) => e.isTrusted && act())
      row.append(b)
    }
    toastEl.append(row)
    root.append(toastEl)
  }

  /** Plaintext is locked on a login step: Sign in with Plaintext? Unlock opens it (the app's own unlock when paired,
   *  else the toolbar popup), and once it's open the background has the page look at its step again, which signs in. */
  let prompting = false
  function unlockPrompt() {
    if (prompting) return
    prompting = true
    const done = () => {
      prompting = false
      closeToast()
    }
    const site = FRAMED ? FIELDS.LOGINS[location.origin][0] : location.hostname.replace(/^www\./, '')
    note(
      say('unlockAsk', `Sign in to ${site} with Plaintext?`, [site]),
      [
        [say('notNow', 'Not now'), () => (done(), ask({ action: 'unlockPrompt', op: 'quiet' }))],
        [
          say('unlock', 'Unlock'),
          async () => {
            done()
            const r = await ask({ action: 'unlockPrompt', op: 'unlock' })
            if (r === false) note(say('unlockFromToolbar', 'Click Plaintext in the toolbar to unlock it. This page signs in once it’s open.'))
            else if (r === 'no_app') note(say('openApp', 'Open the Plaintext app on this computer.'))
          },
          true,
        ],
      ],
      say('unlockLocked', 'Plaintext is locked.'),
    )
  }

  // Lets the background show a waiting save on the toolbar button again after
  // the sign-in navigated (browsers clear the badge then).
  if (!PAYS) ask({ action: 'loaded' })

  // ---------- Login steps: signing in by itself, and the account picker (lib/auto.js) ----------
  //
  // This finds the step a sign-in is on (a username page, a password page, a one-time-code page; an account chooser;
  // a page whose only way in is another account's button) and tells the background, with the email addresses the
  // page shows, which say which account a later step is for. The background decides: it signs in by itself (filling
  // through `fill` with `submit`, like any fill), or offers the picker, which this puts in the page as a frame of
  // the extension's own (picker.html) in the top layer. The frame asks the background for its list, so nothing
  // saved is drawn by this script or reaches the page; this only places it, and learns its height.

  const EMAIL = /^[^@\s]+@[^@\s]+\.[^@\s]+$/

  /** Whose account a site's button signs in with ("Sign in with Google"), or null. Never on Google's own sign-in, whose
   *  consent page links those words to its help. `alone`: a button that says only "Google" counts, or such a link to a
   *  sign-in's address (a page's link to its GitHub says only that too). */
  const wayOf = (b, alone = false) =>
    location.hostname === 'accounts.google.com' ? null : FIELDS.signInWay(label(b), alone && (b.localName !== 'a' || /[/._-](o?auth2?|openid|saml|sso|social|connect|log-?in|sign-?in)(?![a-z])/i.test(b.pathname)))
  /** The site's own buttons for signing in with another account that the person can see, by whose it is. Those that say
   *  only the name count on a page that says it signs in. */
  function ways(step = loginStep()) {
    const out = new Map()
    const alone = Boolean(step) || signsInHere(null)
    for (const b of all('a, button, [role=button]')) {
      if (!/google|apple|github|microsoft|office|azure|entra|amazon|discord|facebook|gitlab|linked ?in|okta|slack|twitter|\bx\b/i.test(`${b.textContent} ${b.getAttribute('aria-label')} ${b.title}`)) continue
      const way = wayOf(b, alone)
      if (way && !out.has(way) && seen(b)) out.set(way, b)
    }
    return out
  }

  /** The site's own passkey button ("Sign in with a passkey"), if it's there. It may be under Plaintext's list. */
  const passkeyButtons = () => all('a, button, [role=button], [role=link], input[type=button], input[type=submit]').filter((b) => FIELDS.passkeyWay(label(b)) && !b.disabled && !kept(b))
  const passkeyButton = () => passkeyButtons().find(shown) ?? null

  /** The email addresses the page shows (Google's password and code steps show the account's, as do chooser lists). */
  function shownEmails() {
    const out = new Set()
    for (const m of (document.body?.innerText ?? '').slice(0, 20000).matchAll(/[\w.+-]+@[\w-]+(?:\.[\w-]+)+/g)) out.add(m[0].toLowerCase())
    for (const e of document.querySelectorAll('[data-email], [data-identifier]')) {
      const v = e.dataset.email ?? e.dataset.identifier
      if (EMAIL.test(v)) out.add(v.toLowerCase())
    }
    return [...out].slice(0, 20)
  }

  /** A code field for a code sent by text message or email: never the login's TOTP. */
  const texted = (f) => {
    const boxes = digitBoxes(f)
    if ((boxes ?? [f]).some((x) => /sms|text|phone|mobile|e-?mail|whatsapp/i.test([x.name, x.id, x.placeholder, x.getAttribute('aria-label'), ...labelsOf(x).map((l) => l.textContent)].join(' ')))) return true
    if (!boxes) return false
    // Boxes name little: what's said around them.
    const around = `${formOf(f)?.innerText ?? ''} ${all('h1, h2, h1 + p, h2 + p').map((h) => h.textContent).join(' ')}`.slice(0, 2000)
    return /sms|whatsapp|text(ed)? (you|message)|\b(sent|send|e-?mailed)\b|by (e-?mail|phone|text)|check your (e-?mail|phone|inbox)/i.test(around) && !/authenticat/i.test(around)
  }

  /** The page's login step, if the person can see it: `{ kind, field, typed }`, where `field` is where the picker
   *  goes and `typed` what's already in the username field. Never a sign-up or change-password form. */
  function loginStep() {
    const fields = loginFields()
    // Only new passwords. (A sign-up form beside the login's own, as Hacker News has, doesn't matter.)
    if (!fields.pw && passwords().length) return null
    const { pw, user, otp } = thisStep(fields)
    if (pw) {
      // A form with two passwords is a sign-up or a password change.
      if (passwords(formOf(pw) ?? document).length > 1 || !seen(pw)) return null
      const u = user && seen(user) ? user : null
      return { kind: 'password', field: u && !u.value ? u : pw, typed: u?.value ?? '', mine: Boolean(u?.value) && made.get(u) === u.value }
    }
    if (otp) return !user && seen(otp) && !texted(otp) ? { kind: 'code', field: otp } : null
    if (user && seen(user) && usernameStep(user)) return { kind: 'username', field: user, typed: user.value, mine: Boolean(user.value) && made.get(user) === user.value }
    return null
  }

  /** A username-first page (the password comes on the next step): a field marked as the username that has a button that
   *  moves on, or one named for it on a page that says it signs in (X shows its button only once something is typed), or
   *  one labelled "Username or email" with such a button on a page that isn't about a forgotten password; and nothing
   *  saying it signs up or subscribes. */
  function usernameStep(user) {
    const b = submitFor(user, true)
    if (b && FIELDS.saysEitherName(reads(user)) && !signsUpHere(b) && ![...pageSays(b), words(location.pathname)].some(FIELDS.newPassword)) return true
    return !signsUpHere(b) && ((Boolean(b) && /\busername\b/.test(user.autocomplete)) || (signsInHere(b) && (Boolean(b) || (forLogin(user) && !(formOf(user) && submits(formOf(user)).some(shown))))))
  }

  /** The page is an account's own (its settings, say, "Login & security"), not a sign-in: its main heading says so, or another or
   *  its title in what it says of signing in (others may be the site's name, or a cookie banner's "Cookie settings"), or it
   *  has a way to sign out. In a frame of the page's own, the pages around it count too. */
  const signedIn = () =>
    (OWN ? WINDOWS.map((w) => w.document) : [document]).some((d) => {
      const says = (e) => e.textContent
      const shows = (h) => h.getClientRects().length > 0
      return (
        [...all('h1', d).filter(shows).map(says), ...[...all('h1, h2', d).map(says), ...d.title.split(/\s[|·–—-]\s/)].filter(FIELDS.signsIn)].some(FIELDS.settles) ||
        all('a, button, [role=button], [role=menuitem]', d).some((b) => FIELDS.signsOut(label(b), b.pathname))
      )
    })

  /** Without a login step: Google's list of ways to prove it's you (its Authenticator is type 6, in every language),
   *  an account chooser (accounts listed by email, as Google's lists them), or only buttons that sign in with another
   *  account. */
  function otherStep() {
    const way = [...document.querySelectorAll('[data-challengetype="6"]:not([data-challengeunavailable="true"])')].find(seen)
    if (way) return { kind: 'methods', field: way }
    const listed = [...document.querySelectorAll('[data-identifier]')].filter((e) => EMAIL.test(e.dataset.identifier) && seen(e))
    if (listed.length) return { kind: 'chooser', field: listed[0], emails: listed.map((e) => e.dataset.identifier.toLowerCase()) }
    const w = ways(null)
    return w.size ? { kind: 'way', field: w.get('Google') ?? [...w.values()][0], ways: [...w.keys()], signs: signsInHere(null) && !signsUpHere(null) && !signedIn() && ![...w.values()].some((b) => /\bconnect\b/i.test(label(b))) } : null
  }

  /** Click the chooser's entry for `email`. */
  function chooseAccount(email) {
    const a = [...document.querySelectorAll('[data-identifier]')].find((e) => e.dataset.identifier.toLowerCase() === email && seen(e))
    ;(a?.closest('[role=link], [role=button], a, button') ?? a)?.click()
  }

  let field = null // the one the mark is in (below)
  let list = null // the list that goes under it (`listFor`), if not a login's
  let offer = null // { nonce, field, list, inner }: the picker the background offered for the step on screen, or (`list`) for a card's, an identity's or a new password's field (`inner`: a card's box in the payment provider's frame `field`)
  let reported = null // the field of the step last reported
  let asking = null // that step, while the background hasn't answered for it: another step or list takes its place
  let keyed = false // it has a passkey button, which the background knows of
  let more = false // one would add passkeys to the list
  let owed = false // another field's list took the place of its own, or of the answer
  let pick = null // { box, frame, field }: the picker showing
  let last = null // { nonce, box, frame }: the last picker drawn, hidden rather than thrown away, so it's back at once
  let closed = false // closed with Escape: focusing the field doesn't bring it back until the next click

  async function report() {
    if (PAYS) return
    pending = 0
    placePicker()
    watchComponents()
    // Nothing that could be a step (no field, no button or link): nothing to look at further.
    if (!all('input, [data-identifier], [data-challengetype], a, button, [role=button]').length) return
    const s = loginStep() ?? otherStep()
    if (!s) return
    if (s.field === reported) {
      // Its passkey button came later.
      if (more || asking) sayKey()
      return
    }
    // The same step, its username typed meanwhile (the list goes by it), or filled for the person to send.
    const same = (filled.has(s.field) && s.field.value) || (s.kind === 'password' && offer?.kind === 'password' && offer.field.isConnected && formOf(offer.field) === formOf(s.field))
    reported = s.field
    if (same) return
    const mine = (asking = {})
    keyed = Boolean(passkeyButton())
    more = owed = false
    const answer = ask({
      action: 'loginStep',
      kind: s.kind,
      emails: s.emails ?? shownEmails(),
      typed: s.typed ?? '',
      mine: s.mine === true,
      // A password or code step that shows no username field, whose page names the account by its email if any.
      alone: s.kind === 'code' || (s.kind === 'password' && s.field.type === 'password'),
      // Whether there's a button that signs in: without one, nothing signs in by itself (the picker still fills). Nor where
      // only the field's label says it's a login's: it may be whom a gift goes to.
      // Buttons for another account alone may also link one to who is signed in, or sign up: pressed only where the page says it signs in.
      submit: s.signs ?? (['chooser', 'methods'].includes(s.kind) || (Boolean(submitFor(s.field, true)) && (s.kind !== 'username' || /\busername\b/.test(s.field.autocomplete) || signsInHere(submitFor(s.field, true))))),
      ways: s.ways ?? [...ways(s).keys()],
      passkey: keyed,
      // The person is in it (its other field too): a frame's step then goes before the page's own.
      focused: document.hasFocus() && (focused() === s.field || Boolean(field && !list && focused() === field)),
    })
    // A passkey button that's still hidden: GitHub's shows once its script has seen what the browser can do. (The
    // background waits a second for one where a passkey is saved.)
    if (!keyed && passkeyButtons().length) {
      for (let i = 1; i <= 10; i++) setTimeout(() => asking === mine && sayKey(), i * 100)
    }
    const r = await answer
    if (asking !== mine) return
    asking = null
    more = r?.passkeys === true
    if (more) sayKey()
    // The page may have put the focus there before this looked (Apple's sign-in does).
    if (focused() === s.field) markIn(s.field)
    // Both settings off: nothing more to look for on this page.
    if (r?.off) return stopWatching()
    // The page's own step goes first: this one once the person goes into its field, or now, if they did meanwhile.
    if (r?.later) {
      owed = true
      if (document.hasFocus() && field && !list && focused() === field) markIn(field)
      return
    }
    if (r?.choose) return chooseAccount(r.choose)
    if (r?.authenticator) return s.field.click()
    if (r?.unlock) return unlockPrompt()
    if (r?.nonce && reported === s.field && s.field.isConnected) {
      // Under the field, when the page has put the focus there; else in the page's top right corner, as other password
      // managers ask, until the person goes into the field.
      // (The focus may be in the step's other field.)
      const at = field && !list && focused() === field ? field : s.field
      offer = { nonce: r.nonce, kind: s.kind, field: s.field, corner: focused() !== at }
      closed = false
      showPicker(at)
    }
  }
  /** Tells the background once the step has a passkey button. */
  function sayKey() {
    if (keyed || !passkeyButton()) return
    keyed = true
    ask({ action: 'pickerShown', passkey: true })
  }
  // Steps often come without a new page (Google's username, password and code pages are one app), so the page is
  // looked at again a moment after it changes.
  // At most 1.5 s late, though: a page that never stops changing (a ticker, an animation) still gets looked at.
  let timer = 0
  let pending = 0
  const changed = () => {
    clearTimeout(timer)
    pending ||= Date.now()
    timer = setTimeout(report, Date.now() - pending > 1500 ? 0 : 400)
  }
  const watcher = new MutationObserver(changed)
  // A form that slides or fades in changes nothing in the tree once it's there.
  if (!PAYS) for (const type of ['transitionend', 'animationend']) document.addEventListener(type, () => stopped || changed(), true)
  const WATCHED = { childList: true, subtree: true, attributes: true, attributeFilter: ['class', 'style', 'hidden', 'type', 'disabled'] }
  if (!PAYS) watcher.observe(document.documentElement, WATCHED)
  // Changes in a component's shadow root, and the focus moving inside one, don't reach the document.
  const watching = new WeakSet()
  let stopped = false
  function watchComponents() {
    for (const r of shadowRoots()) {
      if (watching.has(r)) continue
      watching.add(r)
      if (!stopped) watcher.observe(r, WATCHED)
      r.addEventListener('focusin', onFocusIn, true)
      r.addEventListener('focusout', onFocusOut, true)
    }
  }
  function stopWatching() {
    stopped = true
    watcher.disconnect()
  }
  report()
  // And once more after a moment, for a page whose fields were laid out (or styled into view) after it went idle
  // without anything changing in its tree.
  setTimeout(report, 1500)
  // Back to this page from the history: a step anew.
  addEventListener('pageshow', (e) => {
    if (!e.persisted) return
    reported = null
    report()
  })

  /** The picker under (or, without room, over) `at`, in the top layer: over the page's dialogs and whatever it
   *  stacks, and out of reach of its styles (the shadow root is closed, the frame another origin). `whole`: every
   *  login, whatever is typed. */
  function showPicker(at, whole = false) {
    if (!offer || !at?.isConnected) return
    if (pick && last.nonce === offer.nonce) {
      Object.assign(pick, { field: at, corner: Boolean(offer.corner) })
      return placePicker()
    }
    hidePicker()
    attach()
    if (last?.nonce !== offer.nonce) {
      last?.box.remove()
      const box = document.createElement('div')
      box.className = 'picker'
      box.setAttribute('popover', 'manual')
      const frame = document.createElement('iframe')
      frame.title = TITLES[offer.list] ?? 'Plaintext: choose a login'
      frame.src = `${chrome.runtime.getURL('picker.html')}#${offer.nonce}`
      box.append(frame)
      root.append(box)
      last = { nonce: offer.nonce, box, frame }
    } else {
      const { user } = offer.list ? {} : loginFields()
      ask({ action: 'pickerShown', ...(whole ? { typed: '' } : user && { typed: byHand(user) }) })
    }
    try {
      last.box.showPopover()
    } catch {}
    pick = { box: last.box, frame: last.frame, field: at, corner: Boolean(offer.corner), inner: offer.inner }
    placePicker()
  }
  /** What the person typed in `t`, or nothing: a page's script can put text there too (`execCommand`), and would read
   *  which logins are saved from how the list narrows. */
  const byHand = (t) => (made.get(t) === t.value ? t.value : '')
  const TITLES = { card: 'Plaintext: choose a card', identity: 'Plaintext: choose an identity', new: 'Plaintext: a new password' }
  ownUiBox = () => pick?.box.getBoundingClientRect() ?? null
  function hidePicker() {
    try {
      pick?.box.hidePopover()
    } catch {
      // A browser without popovers.
      pick.box.remove()
      last = null
    }
    pick = null
  }
  /** The offer is over: nothing of it stays. */
  function endOffer() {
    hidePicker()
    last?.box.remove()
    last = offer = null
  }
  /** The page closing it, which the payment provider's frame it's for, if any, can't see. */
  function dropPicker() {
    if (pick?.inner) ask({ action: 'cardLeft', op: 'closed' })
    hidePicker()
  }
  /** The frame's card is inset in it (12px from the top, 14px from the left, 20px from the bottom: room for its
   *  shadow, picker.css), so the card lines up with the field's left edge, 4px from it. */
  function placePicker() {
    if (!pick) return
    if (!pick.field.isConnected || !(usable(pick.field) || wakes(pick.field))) return dropPicker()
    if (pick.corner) {
      pick.box.style.clipPath = ''
      pick.box.style.top = '4px'
      pick.box.style.left = `${Math.max(0, PAGE.innerWidth - pick.box.offsetWidth - 2)}px`
      return
    }
    let r = inPage(pick.field)
    if (pick.inner) {
      // The field's place in its frame, no lower than the frame shows.
      const [x, y] = [r.left + pick.field.clientLeft, r.top + pick.field.clientTop]
      r = { left: x + pick.inner.left, top: y + pick.inner.top, bottom: Math.min(y + pick.inner.bottom, r.bottom) }
    }
    const h = pick.box.offsetHeight
    const below = r.bottom + h - 8 <= PAGE.innerHeight || r.top < h
    pick.box.style.top = `${below ? r.bottom - 8 : r.top - h + 16}px`
    // The frame's see-through edge lies over the field: cut there, or it would take the field's clicks.
    pick.box.style.clipPath = below ? 'inset(8px 0 0)' : 'inset(0 0 16px)'
    pick.box.style.left = `${Math.max(0, Math.min(r.left - 14, PAGE.innerWidth - pick.box.offsetWidth))}px`
  }

  document.addEventListener(
    'keydown',
    (e) => {
      if (!pick || !e.isTrusted || target(e) !== pick.field) return
      // Out of sight, as nothing fits what's typed: the keys are the page's.
      if (!pick.box.offsetHeight && e.key !== 'Escape') return
      // Down from the field into the list; Escape closes it. Firefox doesn't let a page's script move the focus into
      // the extension's frame, so there the field keeps it, and ↑, ↓ and Enter move along the list and pick through
      // the background (the list shows which row they're on).
      if (pick.keys && /^(ArrowDown|ArrowUp|Enter)$/.test(e.key)) {
        e.preventDefault()
        e.stopPropagation()
        ask({ action: 'pickerKey', key: e.key })
      } else if (e.key === 'ArrowDown') {
        e.preventDefault()
        pick.frame.focus()
        if (PAGE.document.activeElement !== host) {
          pick.keys = true
          ask({ action: 'pickerKey', key: e.key })
        }
      } else if (e.key === 'Escape') {
        closed = true
        hidePicker()
      }
    },
    true,
  )
  // What's typed in the username field narrows the list (picker.js `draw`). In any other field typing means doing it by
  // hand, and closes it; emptied again, the list is back. A click elsewhere closes it too. (A click in the frame never
  // reaches this page.)
  document.addEventListener(
    'input',
    (e) => {
      const t = target(e)
      // Typed before the background has answered for the step: by hand, then. (Of a password, only that it's typed.)
      if (e.isTrusted && asking) {
        const { user, pw, otp } = loginFields()
        if ([user, pw, otp].includes(t)) ask({ action: 'pickerTyped', typed: user ? byHand(user) : '' })
      }
      if (!e.isTrusted || !offer || (t !== field && t !== pick?.field)) return
      // Typing goes to the page again, and so does Enter (Firefox).
      if (pick) pick.keys = false
      if (!offer.list && t.type !== 'password' && !codeLike(t)) ask({ action: 'pickerTyped', typed: byHand(t) })
      else if (t.value) return pick?.field === t && hidePicker()
      if (!pick && !closed) showPicker(t)
    },
    true,
  )
  // A click in the field that has the focus already: the list again, after Escape, say.
  document.addEventListener('click', (e) => e.isTrusted && offer && !offer.list && !list && !pick && !PAYS && target(e) === field && showPicker(field), true)
  const pressed = (e) => {
    if (e.isTrusted) closed = false
    if (pick && target(e) !== pick.field && e.target !== host) dropPicker()
  }
  document.addEventListener('pointerdown', pressed, true)

  chrome.runtime.onMessage.addListener((msg, sender, reply) => {
    if (sender.id !== chrome.runtime.id || sender.tab) return false
    // The keyboard shortcut's question: which step, and what the page says about the account.
    if (msg.action === 'hints') {
      const s = loginStep()
      if (msg.step && !s) return false
      reply({ kind: s?.kind ?? null, emails: shownEmails(), typed: s?.typed ?? '', ways: [...ways(s).keys()] })
    }
    if (msg.action !== 'picker') return false
    if (PAYS) {
      if (msg.op === 'back') closed = true
      if (/^(hide|quiet|back|closed)$/.test(msg.op)) listing = null
      return false
    }
    // For another frame's list, or one that's gone from here.
    if (msg.nonce && msg.op !== 'frame' && msg.nonce !== offer?.nonce) return false
    // Another frame's list takes the place of this one's: the step anew once the person is back in it.
    if (msg.op === 'gone' && offer) {
      owed ||= !offer.list
      endOffer()
    }
    // A card field in a payment provider's frame, the one the person is in: the list over this page, under that field.
    if (msg.op === 'frame' && focused()?.localName === 'iframe') {
      hidePicker()
      owed ||= Boolean(asking || (offer && !offer.list))
      asking = null
      offer = { nonce: msg.nonce, field: focused(), list: 'card', inner: msg.box, from: msg.from }
      showPicker(offer.field)
    }
    // The focus left that frame: into the list, or elsewhere. From a frame within `field`, elsewhere may still be in
    // `field`, unless the window itself lost the focus.
    if (msg.op === 'away' && offer?.inner && pick && focused() !== host && (focused() !== pick.field || (msg.deep && msg.from === offer.from && document.hasFocus()))) dropPicker()
    if (msg.op === 'size' && pick) {
      pick.box.style.height = `${msg.h}px`
      placePicker()
    }
    if (msg.op === 'hide' || msg.op === 'quiet') endOffer()
    // Escape in the list: back to the field, without the list coming straight back.
    if (msg.op === 'back') {
      const f = pick?.field
      closed = true
      hidePicker()
      f?.focus()
    }
    if (msg.op === 'clickWay') ways().get(msg.way)?.click()
    if (msg.op === 'clickPasskey') passkeyButton()?.click()
    // The page began waiting for a passkey, after its step had nothing to offer: that step anew.
    if (msg.op === 'look' && !pick && !offer && !prompting && !asking) {
      reported = null
      report()
    }
    // Another frame's step asks to unlock instead: one prompt in a tab.
    if (msg.op === 'asked' && prompting) {
      prompting = false
      closeToast()
    }
    // Plaintext was unlocked from the prompt: the step anew, which now signs in.
    if (msg.op === 'relook') {
      if (prompting) {
        prompting = false
        closeToast()
      }
      reported = null
      report()
    }
    return false
  })

  // ---------- Cards in the page's own card fields ----------

  /** A box for part of a card, or for its holder's name or address (`ofHolder`), in a secure page, in a form with a card's
   *  number in view: what a fill would fill. In a payment provider's frame, which may hold one box, the number may be in
   *  the next one, which for the holder's the background looks for (lib/tabs.js `cardInside`). */
  function cardField(t) {
    if (!(TOP || PAYS) || !isSecureContext || !(t instanceof HTMLInputElement) || !usable(t)) return false
    const holders = ofHolder(t)
    if (!holders && FIELDS.KIND[tokenOf(t)] !== 'card') return false
    return profileFields(holders ? 'holder' : 'card', t).some(([el]) => el === t) && (PAYS || profileFields('card', t).some(([, token]) => token === 'cc-number'))
  }
  /** Which list goes under a field, besides the login step's: cards, a new password, or identities where a form asks for
   *  an address or more than a name and an email address (a newsletter's, say, doesn't). */
  function listFor(t) {
    if (cardField(t)) return 'card'
    if (!TOP || !(t instanceof HTMLInputElement) || !usable(t)) return null
    if (signupField(t)) return 'new'
    if (FIELDS.KIND[tokenOf(t)] !== 'identity' || t === reported) return null
    const fields = profileFields('identity', t)
    const tokens = new Set(fields.map(([, token]) => token))
    return fields.some(([el]) => el === t) && (tokens.size > 2 || (tokens.size > 1 && [...tokens].some((x) => /^(street-address|address-line1|postal-code)$/.test(x)))) ? 'identity' : null
  }
  const ofHolder = (t) => FIELDS.billing(tokenOf(t), describe(t))
  // In a payment provider's frame, the field whose list the page around it shows, and whether the arrows are in the list.
  let listing = null
  let keys = false
  /** The person went into an empty card, identity or new-password field: its list under it. Only by their own click or
   *  Tab there, never as the page loads or moves the focus: a card belongs to no site, so any page could have the list
   *  open and tell from its height whether cards are saved. */
  async function offerList(e) {
    const t = target(e)
    if (!e.isTrusted || closed || t.value || (PAYS ? listing : pick?.field) === t) return
    const list = listFor(t)
    if (!list) return
    if (PAYS) return listIn(t, 'cardStep')
    if (offer?.list !== list || offer.inner) {
      const r = await ask({ action: 'cardStep', kind: list })
      if (r?.nonce) {
        owed ||= Boolean(asking || (offer && !offer.list))
        asking = null
      }
      // Meanwhile the person typed, or went on (to the login, maybe).
      if (!r?.nonce || t.value || focused() !== t) return void (r?.nonce && owed && markIn(focused()))
      offer = { nonce: r.nonce, field: t, list }
    }
    offer.field = t
    showPicker(t)
  }
  /** Have the page around this frame show the list under `t`. False when there's none to show. */
  async function listIn(t, action) {
    listing = t
    keys = false
    const r = await ask({ action, box: boxOf(t), deep: DEEP, holder: ofHolder(t) })
    // (Meanwhile the list of the frame the person came from may have closed, which clears it here too.)
    if (r?.shown && focused() === t) listing = t
    else if (listing === t) listing = null
    return Boolean(r?.shown)
  }
  if (PAYS) {
    const left = (op) => {
      if (op === 'hide') listing = null
      ask({ action: 'cardLeft', op, deep: DEEP })
    }
    // As in the page's own fields: the arrows go to the list, Escape and typing close it, and so does leaving the field.
    document.addEventListener(
      'keydown',
      (e) => {
        if (!listing || !e.isTrusted || target(e) !== listing) return
        if (e.key === 'Escape') {
          closed = true
          left('hide')
        } else if (e.key === 'ArrowDown' || (keys && /^(ArrowUp|Enter)$/.test(e.key))) {
          keys = true
          e.preventDefault()
          e.stopPropagation()
          ask({ action: 'pickerKey', key: e.key })
        }
      },
      true,
    )
    document.addEventListener('input', (e) => e.isTrusted && listing && target(e) === listing && left('hide'), true)
    document.addEventListener(
      'focusout',
      () =>
        setTimeout(() => {
          if (!listing) return
          if (!document.hasFocus()) left('away')
          else if (focused() !== listing) left('hide')
        }, 150),
      true,
    )
  }
  document.addEventListener('click', offerList, true)
  document.addEventListener('keyup', (e) => e.key === 'Tab' && offerList(e), true)

  // ---------- The mark in login and card fields ----------

  const NS = 'http://www.w3.org/2000/svg'
  const mark = document.createElement('button')
  mark.className = 'mark'
  // In a payment provider's frame, often one field, Tab would go from it to the mark, which goes as the field is left, and
  // back to the field: never on to the next frame. (Tab into the empty field opens the list there.)
  if (PAYS) mark.tabIndex = -1
  const svg = document.createElementNS(NS, 'svg')
  svg.setAttribute('viewBox', '0 0 32 32')
  for (const [tag, attrs] of [['circle', { cx: 16, cy: 13, r: 4.5 }], ['path', { d: 'M13.6 15.5h4.8l1.4 9h-7.6z' }]]) {
    const e = document.createElementNS(NS, tag)
    for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v)
    e.setAttribute('fill', 'currentColor')
    svg.append(e)
  }
  mark.append(svg)
  let inside = !DEEP // whether the frame around this one, if any, is one the background takes (null until asked)
  /** How far in from the field's right edge the mark goes: left of the page's own icons drawn over the field (a
   *  show-password eye, a clear button), measured when the field takes focus. */
  let inset = 28
  function insetFor(f) {
    const r = f.getBoundingClientRect()
    const y = r.top + r.height / 2
    let left = r.right
    // From the right edge in to the field's middle: whatever is drawn on top there that isn't the field.
    for (let x = r.right - 2; x > r.left + r.width / 2; x -= 3) {
      const top = stackAt(document, x, y).find((e) => e !== host)
      // Not its own label's text (a floating label), though a button or icon inside the label counts; nor something
      // laid over most of it (a page's own overlay).
      if (!top || top === f || f.contains(top) || holds(top, f)) continue
      if (!top.closest('button, [role=button], a, svg, img, i') && labelsOf(f).some((l) => drawnWithin(l, top))) continue
      const b = top.getBoundingClientRect()
      if (b.width <= r.width / 2) left = Math.min(left, b.left, x)
    }
    return Math.min(Math.max(28, r.right - left + 28), r.width / 2)
  }
  // Keep the field focused while the mark is clicked.
  mark.addEventListener('mousedown', (e) => e.preventDefault())
  mark.addEventListener('click', async (e) => {
    if (!e.isTrusted || !field) return
    const at = field
    closed = false
    const kind = list
    if (PAYS) return (await listIn(at, 'pickerOpen')) || ask({ action: 'openPopup' })
    // The picker, even where it was closed with Not now; it's the extension's own frame, which the page can't read.
    if (offer && !offer.inner && (offer.list ?? null) === kind) {
      // From the mark: under the field, wherever it was offered.
      offer.corner = false
      offer.field = at
      if (!kind && pick) ask({ action: 'pickerTyped', typed: '' })
      return showPicker(at, true)
    }
    const s = kind ? { kind } : loginStep()
    const r = await ask({ action: 'pickerOpen', kind: s?.kind ?? (at.type === 'password' ? 'password' : codeLike(at) ? 'code' : 'username'), emails: shownEmails(), typed: s?.typed ?? '', ways: [...ways(s).keys()], passkey: Boolean(passkeyButton()) })
    if (r?.nonce) {
      offer = { nonce: r.nonce, field: at, list: kind ?? undefined }
      return showPicker(at)
    }
    // The picker is off: filling happens in Plaintext's own popup, which a page can't cover or restyle.
    const opened = await ask({ action: 'openPopup' })
    if (kind) return opened === true || note(say('openForCard', 'Click Plaintext in the toolbar to continue.'))
    if (opened === 'menu') note(say('openFromMenu', 'Open Plaintext from the browser’s menu, under Extensions, to choose a login.'))
    else if (!opened) {
      const keys = navigator.platform.startsWith('Mac') ? '⌘⇧L' : 'Ctrl+Shift+L'
      note(say('openFromToolbar', `Click Plaintext in the toolbar to choose a login, or press ${keys} to fill the best one.`, [keys]))
    }
  })
  function place() {
    placePicker()
    if (!field?.isConnected) return hideMark()
    const r = inPage(field)
    mark.style.top = `${(r.top + r.bottom - 22) / 2}px`
    mark.style.left = `${r.right - inset}px`
    // Out of what its frame shows.
    mark.style.display = r.bottom > r.top ? '' : 'none'
  }
  function hideMark() {
    mark.remove()
    field = null
  }
  function onFocusIn(e) {
    markIn(target(e))
  }
  /** `sure`: the background said a card goes with `t`. */
  function markIn(t, sure) {
    if (!(t instanceof HTMLInputElement) || !usable(t)) return
    const inForm = PAYS ? [] : passwords(formOf(t) ?? document)
    // (A new password in a frame of the page's own has no list yet, and is no login.)
    const isLogin = PAYS || (OWN && signupField(t)) ? false : t === reported || t.type === 'password' || (TEXTY.includes(t.type) && inForm.length && usernameFor(inForm[0]) === t) || (codeLike(t) && loginFields().otp === t)
    const its = listFor(t)
    if (!(isLogin || its) || t.getBoundingClientRect().width < 80) return
    if (PAYS && !sure) {
      const holder = ofHolder(t)
      // The holder's each time: the frame for the card may come later than this one.
      if (!inside || holder) return void ask({ action: 'cardInside', holder }).then((ok) => (inside ||= ok === true) && ok === true && focused() === t && markIn(t, true))
    }
    field = t
    list = its
    mark.title = { card: () => say('fillCard', 'Fill a card'), identity: () => say('fillIdentity', 'Fill an identity'), new: () => say('newPassword', 'Generate a password') }[its]?.() ?? say('signIn', 'Sign in with Plaintext')
    mark.setAttribute('aria-label', mark.title)
    inset = insetFor(t)
    attach()
    root.append(mark)
    place()
    // Another field's list took the place of this step's: the step anew. Or its frame came into view with nothing to say so.
    if (isLogin && !its && !filling && (owed || (OWN && !reported))) {
      owed = false
      endOffer()
      reported = null
      return void report()
    }
    // The picker offered for this step comes back with the focus (unless the person closed it with Escape), under the
    // field. The other lists only with the person's own click or Tab (`offerList`).
    if (offer && !offer.list && !its && !closed && !filling) {
      offer.corner = false
      showPicker(t)
    }
  }
  function onFocusOut() {
    setTimeout(() => {
      if (focused() !== field) hideMark()
      // The other lists go with their field, unless the focus went into them.
      if (offer?.list && pick && ![pick.field, host].includes(focused())) dropPicker()
    }, 150)
  }
  document.addEventListener('focusin', onFocusIn, true)
  document.addEventListener('focusout', onFocusOut, true)
  addEventListener('scroll', place, { passive: true, capture: true })
  addEventListener('resize', place, { passive: true })
  if (OWN) {
    // What's drawn over the page moves with it, closes on a click in it, and goes with this frame.
    const gone = new AbortController()
    for (const w of WINDOWS.slice(1)) {
      for (const type of ['scroll', 'resize']) w.addEventListener(type, place, { passive: true, capture: true, signal: gone.signal })
      w.document.addEventListener('pointerdown', pressed, { capture: true, signal: gone.signal })
      for (const type of ['transitionend', 'animationend']) w.document.addEventListener(type, () => stopped || changed(), { capture: true, signal: gone.signal })
    }
    // The page shows or hides the frame (a sign-in it opens over itself, say), which changes nothing in here.
    new IntersectionObserver(() => stopped || changed(), { threshold: [0, 0.5, 1] }).observe(document.documentElement)
    addEventListener('pagehide', (e) => {
      hideMark()
      endOffer()
      closeToast()
      prompting = false
      host.remove()
      if (!e.persisted) gone.abort()
    })
  }
})()

// Cards, identities and addresses: what a page's field is for, what of an item goes into it, and in what format,
// the colour maths that tells whether its text can be read, and whether a field's new value is the person's edit. A plain script with no state and no DOM: the content script loads it just before content.js (the same isolated
// world), lib/tabs.js imports it, and test/fields.test.mjs runs it under Node.
globalThis.plaintextFields = (() => {
  const CARD = ['cc-name', 'cc-given-name', 'cc-family-name', 'cc-number', 'cc-csc', 'cc-exp', 'cc-exp-month', 'cc-exp-year', 'cc-type']
  const IDENTITY = ['name', 'given-name', 'additional-name', 'family-name', 'email', 'tel', 'organization', 'street-address', 'address-line1', 'address-line2', 'address-level2', 'address-level1', 'postal-code', 'country', 'country-name']
  /** Sign-ins that a company's own pages show in a frame from another of its addresses, and the sites whose https pages
   *  may: the only frames of another origin a login goes into. Each serves only the company's own sign-in, never what
   *  someone else puts up, and each pair is one seen on the real site. The manifest's content_scripts name them too
   *  (test/auto.test.mjs checks they agree). */
  const LOGINS = {
    'https://idmsa.apple.com': ['apple.com', 'icloud.com'], // App Store Connect, iCloud
    'https://app.plex.tv': ['plex.tv'],
    'https://connect.ubisoft.com': ['ubisoft.com'],
    'https://secure.soundcloud.com': ['soundcloud.com'],
    'https://sws-gateway-nr.schwab.com': ['schwab.com'],
    'https://login.gog.com': ['gog.com'],
    'https://passport.aliyun.com': ['aliyun.com'],
    'https://passport.alibabacloud.com': ['alibabacloud.com'],
    'https://dl.reg.163.com': ['163.com'], // NetEase's mail, either of the two
    'https://dl2.reg.163.com': ['163.com'],
    'https://passport.126.com': ['126.com'],
    'https://passport-v6.yeah.net': ['yeah.net'],
    'https://xui.ptlogin2.qq.com': ['qq.com'],
    'https://accounts.douban.com': ['douban.com'],
  }
  /** Whether a frame of `origin` in `page` is that page's company's sign-in. */
  const signInFrame = (page, origin) => {
    const p = new URL(page)
    return p.protocol === 'https:' && Object.hasOwn(LOGINS, origin) && LOGINS[origin].some((s) => p.hostname === s || p.hostname.endsWith(`.${s}`))
  }
  /** Where payment providers serve the card fields that shops frame: the only frames of another origin a card goes into.
   *  Each serves only the provider's own pages, never a shop's. The manifest's content_scripts name them too
   *  (test/auto.test.mjs checks they agree). */
  const PAYS = [
    'https://js.stripe.com',
    'https://checkout.pci.shopifyinc.com', // Shopify, and before it:
    'https://checkout.shopifycs.com',
    ...['', '-us', '-au', '-apse', '-in', '-nea'].map((r) => `https://checkoutshopper-live${r}.adyen.com`),
    'https://assets.braintreegateway.com',
    'https://js.checkout.com',
    'https://checkout-web-components.checkout.com',
    'https://web.squarecdn.com', // Square
    'https://js.mollie.com',
    'https://js.chargebee.com',
    'https://pp.ephapay.net', // Barclaycard Smartpay (HMRC)
    'https://payments.worldpay.com', // Worldpay
    'https://access.worldpay.com',
    'https://flex.cybersource.com', // Cybersource, and Barclaycard Smartpay Fuse
    'https://secureacceptance.cybersource.com',
    'https://js.globalpay.com', // Global Payments
    'https://cdn.eu.trustpayments.com', // Trust Payments
    'https://webservices.securetrading.net',
    'https://js.authorize.net',
    'https://accept.authorize.net',
    'https://core.spreedly.com',
    'https://api.recurly.com',
    'https://api.eu.recurly.com',
  ]
  /** Whether a frame of `origin` in the https page `page` may have a provider's frame in it, for its card fields: one of
   *  the page's own origin, or Proton's payment form, which each of its apps frames from its own API's host
   *  (account.proton.me from account-api.proton.me). No other of the same site: it may be another tenant's. */
  const around = (page, origin) => {
    const p = new URL(page)
    if (p.origin === origin) return true
    const app = /^https:\/\/([a-z]+)\.proton\.me$/.exec(p.origin)
    return Boolean(app) && origin === `https://${app[1]}-api.proton.me`
  }
  /** What a card fills besides its own fields: its holder's name and its billing address. */
  const NAMES = ['name', 'given-name', 'family-name']
  const BILLING = [...NAMES, 'street-address', 'address-line1', 'address-line2', 'address-level2', 'address-level1', 'postal-code', 'country', 'country-name']
  const KIND = Object.fromEntries([...CARD.map((t) => [t, 'card']), ...IDENTITY.map((t) => [t, 'identity'])])
  // autocomplete's words that only say which one (a section, shipping or billing, home or work) or the channel.
  const QUALIFIERS = /^(section-.*|shipping|billing|home|work|mobile|fax|pager|webauthn)$/

  // autocomplete tokens HTML defines that are someone else's (a username, a birthday): such a field is never ours.
  const SPEC = new Set(['honorific-prefix', 'honorific-suffix', 'nickname', 'username', 'new-password', 'current-password', 'one-time-code', 'organization-title', 'address-line3', 'address-level3', 'address-level4', 'cc-additional-name', 'transaction-currency', 'transaction-amount', 'language', 'bday', 'bday-day', 'bday-month', 'bday-year', 'sex', 'url', 'photo', 'tel-country-code', 'tel-area-code', 'tel-local', 'tel-local-prefix', 'tel-local-suffix', 'tel-extension', 'impp'])

  // Names that look like ours but aren't: promo and SMS codes, tax ids, web addresses, searches, a passport's or a
  // licence's number, a date of birth (whose "MM" isn't a card's expiry). Wherever it's said, a card's guess yields.
  const NOT_OURS = /promo|coupon|voucher|discount|\bsms\b|\botp\b|2fa|\bpan ?(no|number|card)\b|\btax\b|\bvat\b|website|\burl\b|\bweb\b|\bip ?address|\bmac ?address|search|captcha|passport|licen[cs]e|\bbirth|\bdob\b/
  // Other cards (gift, loyalty, library, an ID card), likewise, except in words the person reads that say credit or
  // debit first ("Card number (credit, debit or gift card)", but not "Gift card number (not for credit cards)").
  const OTHER_CARD = /gift|\b(loyalty|member(ship)?|library|rewards?|club|store|id|identity|student|health|medicare|insurance|sim|transit|rail) ?(card|number|no)\b/
  const notOurs = (s, read) => {
    if (NOT_OURS.test(s)) return true
    const other = s.search(OTHER_CARD)
    // Not store or account credit, nor after a "no" ("No credit card? Enter a gift card number"). (No lookbehind:
    // Safari before 16.4 can't parse one, and this file loads with every page.)
    const pay = read && !/\b(store|account|shop|site) (credit|debit)\b|\b(no|not|non|without|instead)\b/.test(s.slice(0, other)) ? s.search(/\b(credit|debit)\b/) : -1
    return other >= 0 && !(pay >= 0 && pay < other)
  }
  // Without an autocomplete token, by what the field is called: a card's name, code and expiry before its number
  // (a form's "credit_card[cvv]" is the code), then the more specific names.
  const GUESS = [
    ['cc-csc', /\b(cvc|cvv|csc|cvn|cid)\d?\b|security ?code|card ?(verification|code)|verification ?(number|value)/],
    ['cc-exp-month', /\b(exp|expiry|expiration|card|cc) ?(month|mm)\b|^mm$/],
    ['cc-exp-year', /\b(exp|expiry|expiration|card|cc) ?(year|yy|yyyy)\b|^yy(yy)?$/],
    ['cc-exp', /expir|\bexp\b|exp ?date|\bmm ?\/? ?yy|valid ?(thru|through|until)/],
    ['cc-name', /(card|cc) ?holder|name ?on ?(the )?card|\b(card|cc|credit ?card) ?name\b/],
    ['cc-number', /card ?(number|no|num)\b|\bcc ?(num|number)\b|^credit ?card$|credit ?card ?(number|no|num)\b|cardnumber|creditcardnumber/],
    ['given-name', /first ?name|given ?name|\bfname\b|forename/],
    ['additional-name', /middle ?name|\bmname\b/],
    ['family-name', /last ?name|family ?name|surname|\blname\b/],
    ['organization', /company|organi[sz]ation|business ?name/],
    ['email', /e ?mail/],
    ['tel', /phone|mobile|\btel\b/],
    ['address-line2', /address ?(line)? ?2\b|\baddr ?2\b|street ?2\b|apartment|\bapt\b|\bsuite\b/],
    ['address-line1', /address ?(line)? ?1\b|\baddr ?1\b|street ?1\b/],
    ['postal-code', /\bzip|postal|post ?code/],
    ['address-level2', /\bcity\b|\btown\b|locality|suburb/],
    ['address-level1', /\bstate\b|province|\bregion\b|county/],
    ['country', /country/],
    ['street-address', /address|street|\baddr\b/],
    ['name', /^(full ?)?name$|full ?name|your ?name/],
  ]
  const words = (s) => String(s ?? '').replace(/([a-z])([A-Z])/g, '$1 $2').toLowerCase().replace(/[_\-.[\]]+/g, ' ').trim()

  /** The token a field takes, or null. `f`: { tag, type, autocomplete, name, id, label, placeholder }. */
  function classify(f) {
    if (f.tag === 'input' && !['text', 'email', 'tel', 'number', 'month', 'search', ''].includes(f.type ?? '')) return null
    const marked = String(f.autocomplete ?? '').toLowerCase().split(/\s+/).filter((w) => w && !QUALIFIERS.test(w))
    const t = marked.at(-1) === 'tel-national' ? 'tel' : marked.at(-1)
    if (KIND[t]) return t
    // Marked for something else (a username, a birthday): not ours. A made-up value ("nope", to keep browsers'
    // own autofill out) says nothing, so the name decides.
    if (SPEC.has(t)) return null
    // Each with whether it's words the person reads (a label, a placeholder) rather than a name.
    const sources = [[f.name, false], [f.id, false], [f.label, true], [f.placeholder, true]].map(([x, read]) => [words(x), read])
    for (const [s, read] of sources) {
      if (!s) continue
      if (notOurs(s, read)) return null
      const hit = GUESS.find(([, re]) => re.test(s))
      // A card's guess must hold against every source: a "card_number" labelled "Gift card number" isn't ours.
      if (hit && KIND[hit[0]] === 'card' && sources.some(([x, r]) => x && notOurs(x, r))) return null
      if (hit) return hit[0]
    }
    if (f.type === 'email') return 'email'
    if (f.type === 'tel') return 'tel'
    return null
  }

  /** Whether a field of `token` takes the name or address of a card's holder: not one that says it's for shipping, which
   *  may be somebody else's. */
  const billing = (token, f) => {
    const says = [f.autocomplete, f.name, f.id, f.label, f.placeholder].map(words).join(' ')
    return BILLING.includes(token) && (!/\b(ship(ping)?|deliver(y)?|recipient)\b/.test(says) || /\bbilling\b/.test(says))
  }

  /** Which of `fields` (each `{ token, text, had, ours }`: what the item has for it, what's in it now, what a fill put
   *  there) a fill changes: those it has text for, and those that still hold what the item picked before put there, to be
   *  emptied, so an address isn't a mix of two. An address stays where the item has none, and so does the rest where it
   *  has none of that. */
  const changes = (fields) => fields.filter((f) => f.text || (f.had && f.had === f.ours && fields.some((x) => x.text && place(x.token) === place(f.token))))

  /** What of the holder's `fields` (each as `changes` takes them, with whether it's a menu, `list`) to fill or
   *  empty. A name, and an address, goes in whole or not at all: where the person typed any part of one, theirs stays, and
   *  two never mix. A country is often chosen by the page itself. */
  function holder(fields) {
    const typed = (f) => !f.list && !f.token.startsWith('country') && f.had.trim() && f.had !== f.text && f.had !== f.ours
    const free = (some) => (some.some(typed) ? [] : changes(some))
    const named = (f) => NAMES.includes(f.token)
    return [...free(fields.filter(named)), ...free(fields.filter((f) => !named(f)))]
  }

  /** Whether `token` is a part of an address, not of a name or anything else. */
  const place = (token) => BILLING.includes(token) && !NAMES.includes(token)
  /** Whether a field of `token` is of what `holder` filled: the name when any of that went in, the address likewise. */
  const along = (token, filled) => filled.some((f) => place(f.token) === place(token))

  /** What an item fills: `{ kind, values }`, the values keyed as `value` takes them. Null for other kinds. Never a
   *  card's PIN. */
  function profile(item) {
    const by = new Map()
    const typed = new Map()
    const sections = [] // each one's own, as `by`
    for (const s of item?.sections ?? []) {
      const own = new Map()
      sections.push(own)
      for (const x of s.fields ?? []) {
        const v = String(x.value ?? '').trim()
        if (!v) continue
        const k = words(x.label)
        if (!by.has(k)) by.set(k, v)
        if (!own.has(k)) own.set(k, v)
        if (!typed.has(x.type)) typed.set(x.type, v)
      }
    }
    const get = (...names) => names.map((n) => by.get(n)).find(Boolean) ?? ''
    const place = () => {
      const [street, city, postal] = [['address', 'address 1', 'street', 'street address', 'billing address'], ['city', 'town'], ['postal code', 'zip', 'zip code', 'postcode']]
      // An address in fields of its own is all in one section: of two addresses, the first, never some of each.
      const has = (s, names) => names.some((n) => s.has(n))
      const own = sections.find((s) => has(s, street) && (has(s, city) || has(s, postal))) ?? by
      const get = (...names) => names.map((n) => own.get(n)).find(Boolean) ?? ''
      const separate = get(...city) || get(...postal)
      const a = address(get(...street) || typed.get('address') || '', separate)
      const out = {
        ...a,
        line2: get('address 2', 'address line 2', 'apartment') || a.line2 || '',
        city: get(...city) || a.city || '',
        state: get('state', 'province', 'region', 'county') || a.state || '',
        postal: get(...postal) || a.postal || '',
        country: get('country') || a.country || '',
      }
      const join = (by, ...parts) => parts.filter(Boolean).join(by)
      if (separate && !out.full) out.full = join('\n', out.street, out.line2, join(', ', out.city, join(' ', out.state, out.postal)), out.country)
      return out
    }
    if (item?.kind === 'card') {
      const [year, month] = expiry(get('expiry date', 'expiration date', 'expiry', 'expires', 'exp date'))
      const name = get('cardholder name', 'name on card', 'cardholder', 'name')
      const person = { name, given: name.split(' ')[0], family: name.split(' ').slice(1).join(' '), ...place() }
      return {
        kind: 'card',
        // All that a page gets where the card itself goes into a payment provider's frames.
        holder: person,
        values: {
          ...person,
          number: (get('number', 'card number') || typed.get('card_number') || '').replace(/[\s-]/g, ''),
          csc: get('verification number', 'cvv', 'cvc', 'security code', 'csc'),
          month,
          year,
          type: get('type', 'card type', 'brand') || typed.get('card_type') || '',
        },
      }
    }
    if (item?.kind === 'identity') {
      const given = get('first name', 'given name')
      const middle = get('middle name')
      const family = get('last name', 'family name', 'surname')
      return {
        kind: 'identity',
        values: {
          name: get('full name', 'name') || [given, middle, family].filter(Boolean).join(' '),
          given,
          middle,
          family,
          email: get('email', 'e mail', 'email address') || typed.get('email') || '',
          tel: get('phone', 'telephone', 'mobile', 'phone number') || typed.get('phone') || '',
          organization: get('company', 'organization', 'organisation'),
          ...place(),
        },
      }
    }
    return null
  }

  /** The street, the whole address for a box that takes all of it, and, when the item keeps no city or postcode
   *  of its own, what can be read off the address's own lines. The Identity template keeps one Address field, often
   *  on several lines ("1 Main St\nSpringfield, IL 62701\nUSA"): line 1 is the street, and a later line that reads
   *  as a town ("Springfield, IL 62701", "10115 Berlin") gives the city, state and postcode, the lines between it
   *  and the street line 2, and one digit-free line after it the country. Else, and on one line ("1 Main St, Springfield,
   *  IL, 62701, us", as imports from 1Password kept a card's), what `parted` reads; anything less clear is left empty, but
   *  for the street, the first part. */
  function address(text, separate) {
    const lines = text.split(/\r?\n/).map((l) => l.trim()).filter(Boolean)
    if (lines.length < 2) {
      const one = !separate && text.includes(',')
      return { street: one ? text.split(',')[0].trim() : text.trim(), full: one ? text.trim() : '', ...(one && parted(text)) }
    }
    const out = { street: lines[0], full: lines.join('\n') }
    // The town is the last line, or the one before a digit-free country, and the only line after the street that
    // reads as one (a "1600 Amphitheatre Pkwy" reads as one too, so then nothing is guessed).
    const last = lines.length - 1
    const at = !/\d/.test(lines[last]) ? last - 1 : last
    const towns = lines.filter((l, n) => n > 0 && town(l)).length
    if (separate || towns > 1) return out
    if (at < 1 || !town(lines[at])) return { ...out, ...parted(text) }
    return { ...out, ...town(lines[at]), line2: lines.slice(1, at).join(', '), country: at < last ? lines[last] : '' }
  }
  /** An address's parts, its commas and its line breaks taken alike, as core/src/address.rs `read` has them, or null
   *  when no town can be told: "City, state, postcode", "City, state postcode", or the town in one part, and after it at most
   *  a country. */
  function parted(text) {
    const p = text.split(/[,\n]/).map((x) => x.trim()).filter(Boolean)
    for (const n of [3, 2, 1]) {
      for (let i = 1; i + n <= p.length; i++) {
        const rest = p.slice(i + n)
        if (rest.length > 1 || /\d/.test(rest[0] ?? '')) continue
        if (n === 3 && p[i + 1].length > 3 && !stateCode(p[i + 1])) continue
        const found = town(n === 3 ? `${p[i]}, ${p[i + 1]} ${p[i + 2]}` : p.slice(i, i + n).join(', '))
        if (!found) continue
        // "D-10115 Berlin" says its country before the postcode.
        const letters = n === 1 ? (/^([A-Z]{1,2})-\d/.exec(p[i])?.[1] ?? '') : ''
        const country = rest[0] ?? { A: 'Austria', B: 'Belgium', D: 'Germany', E: 'Spain', F: 'France', I: 'Italy', L: 'Luxembourg' }[letters] ?? letters
        return { street: p[0], line2: p.slice(1, i).join(', '), ...found, country }
      }
    }
    return null
  }
  /** "Springfield, IL 62701", "Springfield, 62701-1234", "10115 Berlin", "D-10115 Berlin", "1015 CJ Amsterdam",
   *  "Vancouver, BC V6B 1A1" or "London SW1A 2AA" → its parts, else null. */
  function town(l) {
    // Canada's and the United Kingdom's postcodes, with letters in them.
    const lettered = '([A-Z]\\d[A-Z] ?\\d[A-Z]\\d|[A-Z]{1,2}\\d[A-Z\\d]? ?\\d[A-Z]{2})$'
    let m = new RegExp(`^([^,\\d]+),\\s*(?:([^,\\d]+?)\\s+)?${lettered}`).exec(l) ?? new RegExp(`^([^,\\d]+?)(?:\\s+([A-Z]{2}))?\\s+${lettered}`).exec(l)
    if (m) return { city: m[1].trim(), state: m[2]?.trim() ?? '', postal: m[3] }
    m = /^([^,\d]+),\s*(?:([^,\d]+?)\s+)?(\d[\d -]{2,8}\d)$/.exec(l)
    if (m) return { city: m[1].trim(), state: m[2]?.trim() ?? '', postal: m[3] }
    m = /^(?:[A-Z]{1,2}-)?(\d{4} ?[A-Z]{2}|\d{4,5})\s+([^\d,]+)$/.exec(l)
    // "1200 Market Street" is a street with its number, not a postcode and a town.
    if (!m || /\b(st|street|ave|avenue|rd|road|blvd|boulevard|pkwy|parkway|dr|drive|ln|lane|way|hwy|highway|broadway)\.?$/i.test(m[2].trim())) return null
    return { city: m[2].trim(), state: '', postal: m[1] }
  }

  /** A card's expiry → [YYYY, MM]: `YYYY-MM` (as the apps keep it), a whole date's, or `MM/YY` or `MM/YYYY`, with any
   *  separator, as `core::dates::month` reads it. */
  function expiry(s) {
    const n = (/^(\d{4}-\d\d?)\D/.exec(s)?.[1] ?? s)
      // The digits of the scripts a phone's keyboard may type.
      .replace(/[\u0660-\u0669\u06f0-\u06f9\u0966-\u096f\u09e6-\u09ef\u0e50-\u0e59\uff10-\uff19]/g, (c) => (c.charCodeAt(0) - (/[\u0966-\u09ef]/.test(c) ? 6 : 0)) & 15)
      .replace(/[\s/.,\-\u200e\u200f\u061c年月日년월일]+/g, ' ').trim()
    const [, year, month] = /^(\d{4}) (\d\d?)$/.exec(n) ?? []
    const [, m = month, y = year] = /^(\d\d?) (\d\d|\d{4})$/.exec(n) ?? []
    const full = y?.length === 2 ? `20${y}` : y
    return m >= 1 && m <= 12 && full >= 1800 && full < 2400 ? [full, m.padStart(2, '0')] : ['', '']
  }

  /** The text for a field of `token`, from `profile`'s values, shaped by the field (`f` as for `classify`, plus
   *  maxLength). Empty when the item has nothing for it. */
  function value(token, v, f = {}) {
    const ph = String(f.placeholder ?? '')
    const short = f.maxLength === 2 || /^\s*yy\s*$/i.test(ph)
    switch (token) {
      case 'cc-name':
      case 'name':
        return v.name ?? ''
      case 'cc-given-name':
        return (v.name ?? '').split(' ')[0]
      case 'cc-family-name':
        return (v.name ?? '').split(' ').slice(1).join(' ')
      case 'cc-number':
        return v.number ?? ''
      case 'cc-csc':
        return v.csc ?? ''
      case 'cc-type':
        return v.type ?? ''
      case 'cc-exp-month':
        return v.month ?? ''
      case 'cc-exp-year':
        return v.year ? (short ? v.year.slice(2) : v.year) : ''
      case 'cc-exp': {
        if (!v.year || !v.month) return ''
        if (f.type === 'month') return `${v.year}-${v.month}`
        const long = /yyyy/i.test(ph) || (f.maxLength >= 7 && !/yy/i.test(ph))
        const sep = /\s\/\s/.test(ph) ? ' / ' : /-/.test(ph) ? '-' : '/'
        const out = `${v.month}${sep}${long ? v.year : v.year.slice(2)}`
        // A spaced "MM / YY" longer than its box takes no spaces, or the page cuts it short.
        return f.maxLength > 0 && out.length > f.maxLength ? out.replaceAll(' ', '') : out
      }
      case 'given-name':
        return v.given ?? ''
      case 'additional-name':
        return v.middle ?? ''
      case 'family-name':
        return v.family ?? ''
      case 'email':
        return v.email ?? ''
      case 'tel':
        return v.tel ?? ''
      case 'organization':
        return v.organization ?? ''
      case 'street-address':
        // A box for the whole address takes all of it; a one-line street box only the street (and line 2).
        if (f.tag === 'textarea' && v.full) return v.full
        return [v.street, v.line2].filter(Boolean).join(f.tag === 'textarea' ? '\n' : ', ')
      case 'address-line1':
        return v.street ?? ''
      case 'address-line2':
        return v.line2 ?? ''
      case 'address-level2':
        return v.city ?? ''
      case 'address-level1':
        // A box for two characters takes the code.
        return (f.maxLength === 2 && stateCode(v.state)) || (v.state ?? '')
      case 'postal-code':
        return v.postal ?? ''
      case 'country':
      case 'country-name':
        return (f.maxLength === 2 && countryCode(v.country)) || (v.country ?? '')
    }
    return ''
  }

  // The card networks as core/src/card.rs spells them (SPELLINGS): the names each goes by, which count inside a longer
  // text too ("Visa Classic"), then the short codes, which count only by themselves. An item's type comes worked out
  // from its number by the Rust (`shown_sections`); this only finds it in a page's menu, as `card::option` does.
  const NETWORKS = [
    [['visa'], ['vi', 'vs']],
    [['mastercard', 'master card'], ['mc', 'master']],
    [['maestro'], []],
    [['american express', 'americanexpress', 'amex'], ['ax', 'ae', 'amx']],
    [['rupay'], ['ru']],
    [['discover'], ['di', 'ds', 'disc']],
    [['diners club', 'dinersclub', 'diners'], ['dc', 'din', 'dn']],
    [['jcb'], ['jc']],
    [['unionpay', 'union pay', '银联', '銀聯'], ['up', 'cup']],
    [['mir', 'мир'], []],
    [['elo'], []],
    [['verve'], []],
    [['troy'], []],
    [['hipercard'], []],
    [['hiper'], []],
    [['dankort'], []],
  ]
  const plain = (s) => String(s ?? '').toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean).join(' ')
  const namedNetwork = (s) => NETWORKS.find(([names, codes]) => names.includes(plain(s)) || codes.includes(plain(s)))
  /** The one network a text names, or undefined. */
  function network(s) {
    const all = NETWORKS.filter(([names]) => names.some((n) => ` ${plain(s)} `.includes(` ${n} `)))
    return namedNetwork(s) ?? (all.length === 1 ? all[0] : undefined)
  }
  /** Of a menu of card types, the option for `text`'s network, by any of its names; -1 when several are ("Visa credit",
   *  "Visa debit"), as a number can't tell which. */
  function networkOption(text, options) {
    const n = network(text)
    if (!n) return -1
    const just = options.findIndex((o) => namedNetwork(o.text) === n || namedNetwork(o.value) === n)
    if (just >= 0) return just
    const hits = options.map((o, i) => (network(o.text) === n ? i : -1)).filter((i) => i >= 0)
    return hits.length === 1 ? hits[0] : -1
  }

  // Countries by their code and their names, in English and the person's languages (the browser knows them), and what
  // else they're called, which core/src/address.rs keeps too, as the states and provinces whose menus go by either.
  const COUNTRY_ALSO =
    'usa US|u s a US|u s US|united states of america US|america US|uk GB|u k GB|gbr GB|great britain GB|england GB|scotland GB|wales GB|northern ireland GB|' +
    'united kingdom of great britain northern ireland GB|holland NL|czech republic CZ|turkey TR|korea KR|korea republic of KR|republic of korea KR|' +
    'korea democratic people s republic of KP|russian federation RU|viet nam VN|iran islamic republic of IR|syrian arab republic SY|moldova republic of MD|' +
    'republic of moldova MD|tanzania united republic of TZ|united republic of tanzania TZ|bolivia plurinational state of BO|' +
    'venezuela bolivarian republic of VE|lao people s democratic republic LA|brunei darussalam BN|macedonia MK|swaziland SZ|burma MM|myanmar MM|' +
    'cabo verde CV|ivory coast CI|congo CG|congo democratic republic of CD|democratic republic of congo CD|hong kong HK|macau MO|macao MO|' +
    'taiwan province of china TW|palestine PS|palestine state of PS|state of palestine PS|vatican VA|holy see VA|holy see vatican city state VA|uae AE|' +
    'east timor TL|micronesia federated states of FM|falkland islands malvinas FK|heard mcdonald islands HM|heard island mcdonald islands HM|saint helena SH|saint helena ascension tristan da cunha SH|french southern territories TF|french southern antarctic lands TF'
  const STATES =
    'AL Alabama|AK Alaska|AZ Arizona|AR Arkansas|CA California|CO Colorado|CT Connecticut|DE Delaware|DC District of Columbia|FL Florida|GA Georgia|' +
    'HI Hawaii|ID Idaho|IL Illinois|IN Indiana|IA Iowa|KS Kansas|KY Kentucky|LA Louisiana|ME Maine|MD Maryland|MA Massachusetts|MI Michigan|MN Minnesota|' +
    'MS Mississippi|MO Missouri|MT Montana|NE Nebraska|NV Nevada|NH New Hampshire|NJ New Jersey|NM New Mexico|NY New York|NC North Carolina|ND North Dakota|' +
    'OH Ohio|OK Oklahoma|OR Oregon|PA Pennsylvania|PR Puerto Rico|RI Rhode Island|SC South Carolina|SD South Dakota|TN Tennessee|TX Texas|UT Utah|' +
    'VT Vermont|VA Virginia|WA Washington|WV West Virginia|WI Wisconsin|WY Wyoming|AB Alberta|BC British Columbia|MB Manitoba|NB New Brunswick|' +
    'NL Newfoundland and Labrador|NS Nova Scotia|NT Northwest Territories|NU Nunavut|ON Ontario|PE Prince Edward Island|QC Quebec|SK Saskatchewan|YT Yukon'
  /** Its words without accents, lower case, less "and" and "the". */
  const bare = (s) => String(s ?? '').normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().split(/[^\p{L}\p{N}]+/u).filter((w) => w && w !== 'and' && w !== 'the').join(' ').replace(/\bst /, 'saint ')
  let countries // bare name or code → code, made when first asked for
  function countryCode(s) {
    if (!countries) {
      countries = new Map()
      const letters = [...'ABCDEFGHIJKLMNOPQRSTUVWXYZ']
      for (const lang of ['en', ...(globalThis.navigator?.languages ?? [])]) {
        const names = new Intl.DisplayNames([lang], { type: 'region', fallback: 'none' })
        for (const code of letters.flatMap((a) => letters.map((b) => a + b))) {
          const name = names.of(code)
          // Not one that's gone, or no country (AN, EU, ZZ).
          if (!name || /^(E[UZ]|UN|QO|X[AB]|ZZ)$/.test(code) || new Intl.Locale(`und-${code}`).region !== code) continue
          countries.set(code.toLowerCase(), code)
          if (!countries.has(bare(name))) countries.set(bare(name), code)
        }
      }
      for (const x of COUNTRY_ALSO.split('|')) countries.set(x.slice(0, -3), x.slice(-2))
    }
    return countries.get(bare(s))
  }
  const states = new Map(STATES.split('|').flatMap((x) => [x.slice(0, 2), x.slice(3)].map((n) => [bare(n), x.slice(0, 2)])))
  const stateCode = (s) => states.get(bare(s))

  const MONTHS = ['january', 'february', 'march', 'april', 'may', 'june', 'july', 'august', 'september', 'october', 'november', 'december']
  /** Which of a select's `options` ([{ value, text }]) to pick for `text` of `token`, or -1. */
  function option(token, text, options) {
    const norm = (s) => String(s ?? '').trim().toLowerCase()
    const want = [norm(text)]
    if (token === 'cc-exp-month') {
      const n = Number(text)
      want.push(String(n), MONTHS[n - 1], MONTHS[n - 1]?.slice(0, 3))
    }
    if (token === 'cc-exp-year') want.push(text.length === 4 ? text.slice(2) : `20${text}`)
    const exact = options.findIndex((o) => want.includes(norm(o.value)) || want.includes(norm(o.text)))
    if (token === 'cc-type' && exact < 0) return networkOption(text, options)
    const code = token.startsWith('country') ? countryCode : token === 'address-level1' && stateCode
    if (code && exact < 0 && code(text)) return options.findIndex((o) => [o.value, o.text].some((x) => code(x) === code(text)))
    if (exact >= 0 || token !== 'cc-exp-month') return exact
    // "01 - January" and the like.
    return options.findIndex((o) => new RegExp(`^0?${Number(text)}\\b`).test(norm(o.text)))
  }

  /** A computed `rgb()`/`rgba()` colour → [r, g, b, a] (0-255, alpha 0-1), else null (other colour spaces). */
  function rgba(c) {
    const m = /^rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:\s*[,/]\s*([\d.]+)(%?))?\s*\)$/.exec(String(c ?? '').trim())
    return m ? [+m[1], +m[2], +m[3], m[4] == null ? 1 : +m[4] / (m[5] ? 100 : 1)] : null
  }
  /** `top` drawn over the opaque `under`, both [r, g, b, a]: the opaque result. */
  const over = (top, under) => [0, 1, 2].map((i) => top[i] * top[3] + under[i] * (1 - top[3])).concat(1)
  /** WCAG's contrast ratio of two opaque colours, 1 (the same) to 21. */
  function contrast(a, b) {
    const lum = (c) => c.slice(0, 3).map((v) => ((v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)).reduce((s, v, i) => s + v * [0.2126, 0.7152, 0.0722][i], 0)
    const [x, y] = [lum(a), lum(b)].sort((m, n) => n - m)
    return (x + 0.05) / (y + 0.05)
  }

  /** Whether `after` is what the person's own edit `e` leaves, and nothing anyone else chose: `e` is the field as the
   *  edit began (`before`, the selection `start`..`end`, whether `before` is what the person made, `clean`), the
   *  edit's `type` and the text it puts in (`data`), and for an input method's text, the value it started on
   *  (`base`). Only at the end of the value, so a page moving the caret can't have the person's characters land in
   *  another order: typing on (the caret at the end), deleting back from the end (one character, with Backspace), an
   *  input method's text after what was there, or with all of the field selected, replacing it. */
  function edited(e, after) {
    const { before, data, start, end, clean, type, base } = e
    // An email field doesn't say where its caret is: at the end, or all of it selected.
    if (end == null && !/Composition/.test(type)) return [before.length, 0].some((s) => edited({ ...e, start: s, end: before.length }, after))
    if (/Composition/.test(type)) return base != null && after === base + data
    const insert = /^insert/.test(type)
    if (before.length && start === 0 && end === before.length) return after === (insert ? data : '')
    if (!clean || start !== end || end !== before.length) return false
    if (after === before) return true
    if (insert) return after === before + data
    if (!/^delete.*Backward$/.test(type) || !before.startsWith(after) || after.length === before.length) return false
    return type !== 'deleteContentBackward' || [...before.slice(after.length)].length === 1
  }

  // ---------- What a page's button says (content.js: pressing it to sign in, telling a login step from a sign-up) ----------
  // A button that moves a sign-in on starts with one of NEXT's words; one that says any of NOT_NEXT's goes another
  // way (another way in, a new account, help, going back) or does something else (deletes, pays, saves, changes,
  // confirms), so it's never pressed, and a form behind one is filled at most. English, German, French, Spanish,
  // Portuguese, Italian, Dutch, Polish, Russian, Ukrainian, Chinese, Japanese, Korean, Turkish, Danish, Norwegian, Swedish,
  // Croatian and Serbian, Hungarian, Hebrew and Uzbek; a page in another language gets its fields filled and
  // the person presses its button. Each language's words that never move on stand beside its words that do, so a
  // button only gets pressed in a language whose refusals are listed too. (`(?!\p{L})`, not `\b`, which only knows
  // ASCII letters: "Далее" would never end a word.)
  const NEXT = new RegExp(
    '^(' +
      [
        'next|continue|proceed|let.s go|sign ?in|log ?in|log ?on|sign ?on|verify|submit',
        'weiter|anmelden|einloggen|fortfahren|bestätigen und weiter|abschicken',
        'suivant|continuer|se connecter|connexion|valider',
        'siguiente|continuar|iniciar sesión|acceder|entrar|verificar',
        'próximo|avançar|seguinte|iniciar sessão',
        'avanti|continua|accedi|verifica',
        'volgende|doorgaan|inloggen|aanmelden',
        'dalej|kontynuuj|zaloguj( się)?',
        'далее|продолжить|войти|вход|подтвердить вход',
        'далі|продовжити|увійти|вхід',
        '登 ?[录錄入]|下一步|继续|繼續',
        'ログイン(する)?|サインイン(する)?|次へ|続ける|続行(する)?',
        '로그인(하기)?|다음|계속(하기)?',
        'giriş yap|oturum aç|devam( et)?|[iİ]leri|sonraki',
        'log ind|fortsæt|næste|logg (inn|på)|fortsett|neste|logga in|fortsätt|nästa',
        'prijavi se|prijava|uloguj se|nastavi|dalje|sljedeće|sledeće|пријави се|пријава|настави|даље|следеће',
        'belépés|belépek|bejelentkezés|bejelentkezem|tovább|folytatás|következő',
        'כניסה|התחברות|התחבר|להתחבר|המשך|הבא',
        'kirish|davom etish|keyingi',
      ].join('|') +
      ')(?!\\p{L})',
    'iu',
  )
  const NOT_NEXT = new RegExp(
    [
      // A captcha's button ("Verify you're human").
      '(you.re|are|am|i.m|be|verify|a) (not |a |an )*(human|robot)(?!\\p{L})|(êtes|es|sou|é|sei|soy|eres) (une? |uma? )?(humain|humano|umano|robot)|captcha',
      'forgot|reset|create|sign ?up|register|join|google|apple|facebook|microsoft|github|twitter|passkey|security key|another|different|back|cancel|resend|send|help|try|use |delete|remove|close|deactivate|pay|purchase|buy|order|checkout|save|change|update|transfer|confirm|authori[sz]e|approve|allow',
      'vergessen|zurücksetzen|erstellen|registrier|konto anlegen|passkey|sicherheitsschlüssel|ander|zurück|abbrechen|erneut|senden|hilfe|löschen|entfernen|schließen|zahl|kauf|bestell|kasse|speichern|ändern|aktualisier|überweis|autorisier|genehmig|erlaub|(?<!\\p{L})mit ',
      'oubli|réinitialis|créer|inscri|autre|retour|annuler|renvoyer|envoyer|aide|supprimer|retirer|fermer|pay|achet|command|enregistrer|modifier|mettre à jour|virement|confirmer|autoriser|approuver|avec ',
      'olvid|restablec|crear|regist|otra|otro|volver|cancelar|reenviar|enviar|ayuda|eliminar|borrar|quitar|cerrar|pagar|comprar|pedido|guardar|cambiar|actualizar|transferir|confirmar|autorizar|aprobar|permitir|(?<!\\p{L})con ',
      'esquec|redefinir|criar|outra|outro|voltar|reenviar|enviar|ajuda|excluir|remover|fechar|pagar|comprar|salvar|alterar|atualizar|confirmar|autorizar|aprovar|permitir|(?<!\\p{L})com ',
      'dimentica|reimposta|crea|registra|altr|indietro|annulla|invia|aiuto|elimina|rimuovi|chiudi|paga|acquista|ordina|salva|modifica|aggiorna|conferma|autorizza|approva|consenti|(?<!\\p{L})con ',
      'vergeten|herstel|aanmaken|registreer|ander|terug|annuleer|verstuur|stuur|hulp|verwijder|sluit|betaal|koop|bestel|opslaan|wijzig|bijwerken|bevestig|autoriseer|goedkeur|toestaan|(?<!\\p{L})met ',
      'zapomnia|resetuj|utwórz|załóż|zarejestruj|inn\\p{L}|wstecz|wróć|anuluj|wyślij|pomoc|usuń|zamknij|zapłać|płać|kup|zamów|zapisz|zmień|aktualizuj|przelew|potwierdź|autoryzuj|zatwierdź|zezwól|przez ',
      'забыл|сброс|создать|регистр|друг|назад|отмена|отменить|отправить|повторно|помощь|удалить|закрыть|оплат|купить|заказ|сохранить|изменить|обновить|перевод|подтвердить(?! вход)|разрешить|через ',
      'забул|скинути|створити|реєстр|інш|назад|скасувати|надіслати|повторно|допомога|видалити|закрити|оплат|купити|замов|зберегти|змінити|оновити|переказ|підтвердити|дозволити|через ',
      '忘记|忘記|重置|重設|注册|註冊|创建|建立|其他|返回|取消|发送|發送|获取|獲取|帮助|幫助|删除|刪除|移除|关闭|關閉|支付|付款|购买|購買|订单|訂單|保存|儲存|更改|修改|更新|转账|轉帳|确认|確認|授权|授權|批准|允许|允許|微信|手机|手機|短信|扫码|掃碼|使用',
      '忘れ|リセット|登録|作成|別の|他の|戻る|キャンセル|再送|送信|ヘルプ|削除|閉じる|支払|購入|注文|変更|振込|送金|承認|許可|パスキー',
      '잊|재설정|가입|만들기|생성|다른|뒤로|취소|다시|보내기|전송|도움말|삭제|제거|닫기|결제|구매|주문|저장|변경|수정|업데이트|이체|송금|확인|승인|허용|패스키',
      'unut|sıfırla|oluştur|kaydol|kayıt|üye ol|başka|farklı|geri|iptal|yeniden|gönder|yardım|(?<!\\p{L})sil|kaldır|kapat|(?<!\\p{L})öde|satın|sipariş|kaydet|değiştir|güncelle|aktar|havale|onayla|yetkilendir|izin ver| ile ',
      '(?<!\\p{L})(glemt|nulstil|opret|tilmeld|registrer|tilbage|annuller|hjælp|slet|fjern|betal|køb|bestil|ændr|opdater|overfør|bekræft|godkend|tillad|opsig|afslut|kasse|med |(anden|andet|andre|send|luk|gem|skift)(?!\\p{L}))',
      '(?<!\\p{L})(tilbakestill|opprett|tilbake|avbryt|hjelp|slett|kjøp|bestill|lagre|endre|oppdater|bekreft|godkjenn|tillat|avslutt|(annen|annet|lukk|bytt)(?!\\p{L}))',
      '(?<!\\p{L})(glömt|återställ|skapa|registrera|tillbaka|skicka|hjälp|ta bort|radera|stäng|köp|beställ|spara|ändra|uppdatera|överför|bekräfta|godkänn|tillåt|kassa|avsluta|(annan|annat|andra|byt)(?!\\p{L}))',
      '(?<!\\p{L})(zaborav|reset|stvori|kreiraj|napravi|registr|natrag|nazad|odustani|odustaj|otkaž|otkaz|pošalji|slanj|pomoć|izbri|obriši|brisanj|uklon|uklanj|zatvori|zatvaranj|plaća|naruč|kupnj|kupovin|blagajn|spremi|sačuvaj|promijen|promen|ažurir|prijenos|prenos|potvrdi|odobri|dopusti|dozvoli|problem|preko |putem |(plati|kupi|drug[aeiou]|drugi[mh])(?!\\p{L}))',
      '(?<!\\p{L})(заборав|ресет|направи|региструј|отказ|откаж|пошаљи|слањ|помоћ|обриши|брисањ|уклон|уклањ|затвори|затварањ|плат|плаћ|купи|куповин|благајн|наруч|сачувај|промен|ажурир|пренос|потврди|одобри|дозволи|проблем|преко |путем )',
      '(?<!\\p{L})(elfelejt|létrehoz|regisztr|vissza|mégse|küld|segítség|töröl|törl|eltávolít|bezár|megszünt|lezár|fizet|kifizet|vásárl|megvásárl|vétel|rendel|megrendel|pénztár|mentés|mentsd|módosít|változtat|frissít|utal|átutal|jóváhagy|megerősít|engedélyez|más(ik)?(?!\\p{L}))|fiókkal|(?<=\\p{L})-[vk][ae]l(?!\\p{L})',
      'שכח|איפוס|אפס|צור |יצירת|הרשמה|הירשם|אחר|חזרה|חזור|ביטול|בטל|שלח|עזרה|מחק|הסר|סגור|תשלום|שלם|קנה|קני|רכישה|קופה|הזמנה|מחיק|סגיר|שמור|שנה|עדכן|העבר|אשר|אישור|אפשר|באמצעות|(?<!\\p{L})עם ',
      '(?<!\\p{L})(unut|tikla|yarat|ro.yxat|boshqa|orqaga|bekor|qayta|yubor|yordam|o.chir|yopish|yoping|to.la|to.lov|sotib|xarid|buyurtma|saqla|o.zgartir|yangila|tasdiq|ruxsat)| bilan ?| orqali ?',
    ].join('|'),
    'iu',
  )
  /** The button moves a sign-in on: Plaintext may press it. */
  const movesOn = (says) => (NEXT.test(says) && !NOT_NEXT.test(says)) || signsUpToo(says)
  /** "Sign up / Log in", in either order and nothing more: one button for both. */
  const signsUpToo = (says) => {
    const parts = says.trim().split(/\s*(?:[/|·&]|(?<!\p{L})(?:or|and|oder|und|ou|et|o|y|e|of|en|lub|i)(?!\p{L}))\s*/iu)
    return parts.length === 2 && parts.some((p) => SIGN_UP.test(p)) && parts.some((p) => IN.test(p) && NEXT.test(p) && !NOT_NEXT.test(p))
  }
  const SIGN_UP = /^(sign ?up|register|join|create (an )?account|registrieren|s.inscrire|registrarse|crear cuenta|registrar|criar conta|registrati|registreren|zarejestruj się)$/i
  /** The page says it signs up or subscribes, not in. */
  const UP = /sign ?up|register|create|join|subscribe|newsletter|registrier|erstellen|inscri|créer|abonn|regist|crear|criar|suscrib|assinar|iscriviti|crea |aanmaken|abonneer|zarejestruj|utwórz|załóż|subskryb|регистр|создать|подпис|реєстр|створити|підпис|注册|註冊|订阅|訂閱|创建|建立帳|登録|作成|購読|가입|만들기|구독|kaydol|kayıt ol|üye ol|oluştur|abone|(?<!\p{L})(opret|opprett|tilmeld|skapa|stvori|kreiraj|napravi|létrehoz|ro.yxatdan)|регистру|הרשמה|הירשם/iu
  const signingUp = (says) => UP.test(says)
  /** The page says it signs in (a username-first page that doesn't mark its field as the username). */
  const IN = /(?<!\p{L})((sign|log) ?(in|on)|anmelden|einloggen|anmeldung|se connecter|connexion|iniciar sesi[oó]n|acceder|iniciar sessão|entrar|accedi|accesso|inloggen|aanmelden|zaloguj|logowanie|войти|вход|увійти|вхід|log ind|logg (inn|på)|logga in|inloggning|innlogging|prijava|prijavi se|uloguj se|пријава|пријави се|belépés|bejelentkezés|kirish|כניסה|התחברות|התחבר)(?!\p{L})|登[录錄入]|ログイン|サインイン|로그인|giriş yap|oturum aç/iu
  const signsIn = (says) => IN.test(says)
  /** One line that offers both ("Sign in or create an account"): the same step does either. Not a sign-up's "Already have
   *  an account? Sign in". */
  const signsInOrUp = (says) => IN.test(says) && UP.test(says) && !/[?？]|already|have an account/i.test(says)
  /** Words for choosing a new password: a password field there is for a new one, on whatever page. */
  const newPassword = (says) =>
    /reset|recover|forgot|(new|choose|create|set|change|update) (a |your )*(new )?password|zurücksetzen|vergessen|neues passwort|oubli|réinitialis|nouveau mot|olvid|restablec|nueva contrase|esquec|redefinir|nova senha|dimenticat|reimposta|nuova password|vergeten|nieuw wachtwoord|zapomnia|nowe hasło|забыл|сброс|новый пароль|забул|скинути|новий пароль|重置|重設|找回|设置密码|設定密碼|新密码|新密碼|再設定|新しいパスワード|재설정|새 비밀번호|yeni (şifre|parola)|glemt|nulstil|ny adgangskode|tilbakestill|nytt passord|glömt|återställ|nytt lösenord|zaborav|nova lozinka|заборав|нова лозинка|elfelejt|új jelszó|שכח|איפוס|סיסמה חדשה|unutdi|yangi parol/iu.test(says)

  /** A site's own way in with a passkey ("Sign in with a passkey", "Use a passkey"): never one that makes, manages or
   *  explains them. */
  const PASSKEY = /pass ?key|clés? d.(accès|identification)|(llaves?|claves?) de (acceso|paso)|chaves? de acesso|chiav[ei] d.accesso|toegangssleutel|klucz\p{L}* dostępu|ключ\p{L}* (доступа|доступу|входа)|geçiş anahtar|lösennyck|kunci sandi|khóa truy cập|พาสคีย์|مفاتيح المرور|مفتاح( ال)?مرور|पासकी|パスキー|패스키|通行密[钥鑰]|通行金[钥鑰]|密碼金鑰/iu
  const NOT_PASSKEY = /creat|\badd|set ?up|regist|manag|delet|remov|renam|learn|what|why|about|help|how |more info|erstell|hinzuf|einricht|verwalt|entfern|lösch|erfahr|was ist|créer|ajout|configur|gérer|supprim|savoir|crear|añad|agreg|gestion|elimin|más info|criar|adicion|geren|gerir|remover|saiba|crea|aggiung|gestis|rimuov|scopri|aanmaken|toevoeg|beheer|verwijder|utwórz|dodaj|zarządz|usuń|созда|добав|управл|удал|подробн|створ|дода|керува|видал|作成|追加|管理|削除|創建|创建|添加|新增|刪除|删除|만들|추가|관리|삭제|oluştur|ekle|yönet|kaldır|[?？]/iu
  const passkeyWay = (says) => says.length < 60 && PASSKEY.test(says) && !NOT_PASSKEY.test(says)

  /** Whose account a site may sign in with (`core::signin::PROVIDERS`, in its order), each by the words for it on a button. */
  const WAYS = Object.entries({ Google: 'google', Apple: 'apple', GitHub: 'github', Microsoft: 'microsoft|office ?365|azure|entra id', Amazon: 'amazon', Discord: 'discord', Facebook: 'facebook', GitLab: 'gitlab', LinkedIn: 'linked ?in', Okta: 'okta', Slack: 'slack', X: 'x|twitter' })
    // (Not `\b`: Japanese and Korean put the next word right after the name. And a button that says only "X" closes something.)
    .map(([name, words]) => ({ name, there: new RegExp(`(?<![a-z\\d])(${words})(?![a-z\\d])`, 'i'), alone: new RegExp(`^(${words.replace('x|', '')})$`, 'i'), english: new RegExp(`\\b((sign|log) ?(in|on|up)|continue|connect) (with|using|via|through) (your |my |an? )?(${words})(?![a-z\\d])`, 'i') }))
  /** "Continue", "sign in" and the like in the other languages, anywhere in a button's words. */
  const GO_ON =
    /(?<!\p{L})(weiter|fortfahren|anmelden|einloggen|continuer|connect(er|ez)|connexion|continuar|iniciar sesi[oó]n|iniciar sessão|acceder|entrar|entra|continua|accedi|doorgaan|inloggen|aanmelden|kontynuuj|zaloguj|продолжить|войти|вход|продовжити|увійти|вхід|devam|giriş yap(ın)?|oturum aç(ın)?|fazer login|log ind|fortsæt|logg inn|fortsett|logga in|fortsätt|prijavi|nastavi|пријави|настави|bejelentkezés|belépés|folytatás|התחבר|התחברות|המשך|kirish|davom)(?!\p{L})|続ける|続行|ログイン|サインイン|로그인|계속|登[录錄入]|继续|繼續/iu
  const NOT_WAY = /(?<![a-z\d])(learn|about|how|help|more|pay|wallet|authenticator|verify|enterprise|calendar|drive|can.?t|don.?t|trouble)(?![a-z\d])|google (play|maps)|app store/iu
  /** A button that takes that way off or changes it, in settings ("Disable Sign in with Google"). */
  const UNDOES = /(?<!\p{L})(remov|disabl|disconnect|unlink|revok|delet|turn(ed)? off|deactivat|stop|manag|switch|chang|trenn|entfern|deaktiv|entkoppel|verwalt|lösch|déconnect|dissoci|supprim|désactiv|retir|gér|desconect|desvincul|elimin|quitar|desactiv|desativ|remover|gestion|geren|scolleg|disconnett|rimuov|disattiv|gestis|ontkoppel|verwijder|uitschakel|beheer|odłącz|usuń|wyłącz|zarządz|отключ|отвяз|удал|управл|від.єдн|відключ|видал|керув|fjern|afbryd|frakobl|koble fra|administr|ta bort|inaktiver|koppla|hantera|isključ|uklon|odspoj|onemoguć|upravlj|искључ|уклон|онемогућ|kikapcsol|eltávol|letilt|leválaszt|kezel|töröl|törl|o.chir|הסר|נתק|השבת|ביטול)|bağlantısını kes|kaldır|kikapcsol|停用|关闭|關閉|取消|解除|削除|無効|管理|해제|삭제|관리|断开|斷開|解绑|解綁|删除|刪除|移除/iu
  /** The page is about an account someone is signed in to (its settings, its security, its ways to sign in), so not itself a
   *  sign-in though it may say "Login & security". */
  const SETTLES = /(?<!\p{L})(settings?|preferences|security|profile|(sign|log)[ -]?[io]n (methods|options|details)|third.party (sign|log)[ -]?in|connections|(connected|linked) (accounts?|apps?|logins?)|einstellungen|sicherheit|profil|verknüpfte|méthodes de connexion|paramètres|préférences|sécurité|comptes (liés|associés)|ajustes|configuración|preferencias|seguridad|perfil|cuentas vinculadas|configurações|definições|preferências|segurança|contas (vinculadas|associadas)|impostazioni|preferenze|sicurezza|profilo|account collegati|instellingen|voorkeuren|beveiliging|profiel|ustawienia|bezpieczeństwo|настройки|безопасность|профиль|налаштування|безпека|профіль|ayarlar|güvenlik|indstillinger|sikkerhed|innstillinger|sikkerhet|inställningar|säkerhet|postavke|sigurnost|podešavanja|bezbednost|подешавања|безбедност|beállítások|biztonság|sozlamalar|xavfsizlik|ה?הגדרות|ו?אבטחה)(?!\p{L})|設定|セキュリティ|설정|보안|设置|設置|安全/iu
  const settles = (says) => SETTLES.test(says)
  /** A button or link that signs out, by its words or its address: whoever is on the page is signed in. */
  const OUT = /^((sign|log) ?(out|off)|abmelden|ausloggen|se déconnecter|déconnexion|cerrar sesi[oó]n|salir|terminar sessão|encerrar sessão|sair|esci|disconnetti|uitloggen|afmelden|wyloguj|выйти|выход|вийти|вихід|çıkış|oturumu kapat|log ud|logg ut|logga ut|odjav|одјав|kijelentkez|התנתק|chiqish|ログアウト|サインアウト|로그아웃|退出|登出|注销)/iu
  const signsOut = (says, path = '') => (says.length < 40 && OUT.test(says)) || /[/._-](sign|log)[-_]?(out|off)(?![a-z])/i.test(path)
  /** Whose account a button signs in with ("Sign in with Google", "Weiter mit Apple"), or null. `alone`: one that says
   *  only the name counts too. */
  function signInWay(says, alone = false) {
    if (!says || says.length >= 60 || NOT_WAY.test(says) || UNDOES.test(says)) return null
    const named = WAYS.filter((w) => w.there.test(says))
    const w = named.find((w) => w.english.test(says)) ?? (named.length === 1 && ((GO_ON.test(says) && !UP.test(says)) || (alone && named[0].alone.test(says))) ? named[0] : null)
    return w?.name ?? null
  }

  // ---------- A username field known only by what the person reads (content.js `usernameFor`) ----------
  const USERNAME =
    /user ?(name|id)|\be-?mail|\blog ?[io]n\b|benutzer(name|kennung)|nutzername|anmeldename|identifiant|nom d.utilisateur|usuario|usuário|nome utente|gebruikersnaam|użytkownik|логин|имя пользователя|логін|ім.я користувача|ユーザー|メールアドレス|用户名|邮箱|아이디|이메일/iu
  const NOT_USERNAME = /search|filter|captcha|domain|work ?space|company|organi[sz]ation|tenant|coupon|promo|voucher|invite|newsletter|subscri|phone number|first ?name|last ?name|surname|full ?name|birth|post ?code|\bzip\b|street|amount|\bcity\b|\bsuche|recherch|busca|cerca|zoek|szuk|поиск|пошук|検索|キーワード|搜索|关键词|關鍵詞|검색|(?<!\p{L})ara(?!\p{L})/iu
  /** Words that say a field takes a username or an email address. */
  const saysUsername = (says) => USERNAME.test(says) && !NOT_USERNAME.test(says)
  /** "Username or email": a sign-in's, since a newsletter or a sign-up asks for one of them. */
  const saysEitherName = (says) =>
    saysUsername(says) && /user ?name|benutzername|nutzername|nom d.utilisateur|identifiant|usuario|usuário|nome utente|gebruikersnaam|użytkownik|имя пользователя|ім.я користувача|ユーザー|用户名|用戶名|아이디/iu.test(says) && /mail|correo|почт|пошт|メール|邮箱|郵箱|이메일/iu.test(says)
  /** A code or token of two-step sign-in, of whatever kind. */
  const saysMfa = (says) =>
    /(?<![a-z\d])(mfa|2fa|tfa|totp|(two|2|multi)[- ]?factor|authenticat(or|ion))(?![a-z\d])/i.test(says) &&
    /(?<!\p{L})(code|codice|código|kode?|kodu|код|token)(?!\p{L})|コード|코드|代[码碼]|[验驗][证證][码碼]/iu.test(says)
  /** What isn't an authenticator app's: sent by text or email, for recovering the account, or a program's. */
  const NOT_APP = new RegExp(
    [
      // by text, phone or email
      'sms|text|phone|mobil|tel[eé]f|telem|téléphone|телефон|handy|portable|móvil|celular|cellulare|ponsel|telepon|手机|手機|電話|电话|携帯|휴대|전화|смс|сообщен|повідомл|短信|簡訊|简讯|ショートメッセージ|문자|messag|mensa|mesaj|wiadomoś|nachricht|pesan',
      'e-?mail|e-?post|correo|courriel|surel|почт|пошт|メール|邮箱|邮件|郵件|郵箱|이메일|whatsapp|\\bsent\\b|enviad',
      // for recovering the account
      'recover|back[- ]?up|emergen[cz]|emergên|scratch|rescue|reserv|r[eé]cup[eé]r|secours|respaldo|riserva|herstel|notfall|ersatz|återställ|odzysk|zapasow|восстанов|резервн|запасн|відновл|kurtarma|yedek|pemulihan|cadangan|khôi phục|リカバリ|復旧|復元|救援|予備|バックアップ|恢[复復]|备用|備用|备份|備份|복구|백업|예비',
      // a program's
      'secret|\\bapi\\b|oauth|access token|(client|device) authentication|(?<!(factor|[2mt]fa|totp)\\)?\\s)authentication token',
    ].join('|'),
    'iu',
  )
  /** A box for an authenticator app's code, which AWS says only in the label ("MFA code", "Code MFA", "MFA コード"). */
  const saysAppCode = (says) => saysMfa(says) && !NOT_APP.test(says)
  /** A code, however it comes. */
  const CODE =
    /(?<!\p{L})((verification|confirmation|one[- ]?time|security|authentication|sms|(\d|six)[- ]?digit) (code|passcode|pin)|one[- ]?time password|otp|(verifizierungs|bestätigungs|sicherheits)code|code de (vérification|confirmation|sécurité)|código de (verifica|confirma|segur)\p{L}+|codice di (verifica|conferma|sicurezza)|verificatiecode|kod weryfikacyjny|код (подтверждения|підтвердження)|doğrulama kodu|kode verifikasi)(?!\p{L})|(検証|認証|確認)コード|(확인|인증) ?코드|인증번호|[验驗][证證][码碼]/iu
  /** Words that say it takes something else. */
  const saysNotUsername = (says) => NOT_USERNAME.test(says) || saysMfa(says) || CODE.test(says)

  return { LOGINS, signInFrame, PAYS, around, classify, billing, changes, holder, place, along, profile, value, option, KIND, rgba, over, contrast, edited, movesOn, signingUp, signsIn, signsInOrUp, newPassword, passkeyWay, signInWay, settles, signsOut, WAYS: WAYS.map((w) => w.name), saysUsername, saysEitherName, saysNotUsername, saysAppCode }
})()

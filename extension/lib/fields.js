// Cards, identities and addresses: what a page's field is for, what of an item goes into it, and in what format.
// A plain script with no state and no DOM: the content script loads it just before content.js (the same isolated
// world), background.js imports it, and test/fields.test.mjs runs it under Node.
globalThis.plaintextFields = (() => {
  const CARD = ['cc-name', 'cc-given-name', 'cc-family-name', 'cc-number', 'cc-csc', 'cc-exp', 'cc-exp-month', 'cc-exp-year', 'cc-type']
  const IDENTITY = ['name', 'given-name', 'additional-name', 'family-name', 'email', 'tel', 'organization', 'street-address', 'address-line1', 'address-line2', 'address-level2', 'address-level1', 'postal-code', 'country', 'country-name']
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

  /** What an item fills: `{ kind, values }`, the values keyed as `value` takes them. Null for other kinds. Never a
   *  card's PIN. */
  function profile(item) {
    const by = new Map()
    const typed = new Map()
    for (const s of item?.sections ?? []) {
      for (const x of s.fields ?? []) {
        const v = String(x.value ?? '').trim()
        if (!v) continue
        const k = words(x.label)
        if (!by.has(k)) by.set(k, v)
        if (!typed.has(x.type)) typed.set(x.type, v)
      }
    }
    const get = (...names) => names.map((n) => by.get(n)).find(Boolean) ?? ''
    if (item?.kind === 'card') {
      const [year, month] = expiry(get('expiry date', 'expiration date', 'expiry', 'expires', 'exp date'))
      return {
        kind: 'card',
        values: {
          name: get('cardholder name', 'name on card', 'cardholder', 'name'),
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
      const a = address(get('address', 'address 1', 'street', 'street address') || typed.get('address') || '', get('city', 'town') || get('postal code', 'zip', 'zip code', 'postcode'))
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
          ...a,
          line2: get('address 2', 'address line 2') || a.line2 || '',
          city: get('city', 'town') || a.city || '',
          state: get('state', 'province', 'region', 'county') || a.state || '',
          postal: get('postal code', 'zip', 'zip code', 'postcode') || a.postal || '',
          country: get('country') || a.country || '',
        },
      }
    }
    return null
  }

  /** The street, the whole address for a box that takes all of it, and, when the item keeps no city or postcode
   *  of its own, what can be read off the address's own lines. The Identity template keeps one Address field, often
   *  on several lines ("1 Main St\nSpringfield, IL 62701\nUSA"): line 1 is the street, and a later line that reads
   *  as a town ("Springfield, IL 62701", "10115 Berlin") gives the city, state and postcode, the lines between it
   *  and the street line 2, and one digit-free line after it the country. Anything less clear is left empty. One
   *  line ("1 Main St, Springfield, 62701", as imports keep it) gives its first part as the street. */
  function address(text, separate) {
    const lines = text.split(/\r?\n/).map((l) => l.trim()).filter(Boolean)
    if (lines.length < 2) {
      const one = !separate && text.includes(',')
      return { street: one ? text.split(',')[0].trim() : text.trim(), full: one ? text.trim() : '' }
    }
    const out = { street: lines[0], full: lines.join('\n') }
    // The town is the last line, or the one before a digit-free country, and the only line after the street that
    // reads as one (a "1600 Amphitheatre Pkwy" reads as one too, so then nothing is guessed).
    const last = lines.length - 1
    const at = !/\d/.test(lines[last]) ? last - 1 : last
    const towns = lines.filter((l, n) => n > 0 && town(l)).length
    if (separate || at < 1 || towns !== 1 || !town(lines[at])) return out
    return { ...out, ...town(lines[at]), line2: lines.slice(1, at).join(', '), country: at < last ? lines[last] : '' }
  }
  /** "Springfield, IL 62701", "Springfield, 62701-1234", "10115 Berlin", "D-10115 Berlin" or "1015 CJ Amsterdam" →
   *  its parts, else null. */
  function town(l) {
    let m = /^([^,\d]+),\s*(?:([^,\d]+?)\s+)?(\d[\d -]{2,8}\d)$/.exec(l)
    if (m) return { city: m[1].trim(), state: m[2]?.trim() ?? '', postal: m[3] }
    m = /^(?:[A-Z]{1,2}-)?(\d{4} ?[A-Z]{2}|\d{4,5})\s+([^\d,]+)$/.exec(l)
    // "1200 Market Street" is a street with its number, not a postcode and a town.
    if (!m || /\b(st|street|ave|avenue|rd|road|blvd|boulevard|pkwy|parkway|dr|drive|ln|lane|way|hwy|highway|broadway)\.?$/i.test(m[2].trim())) return null
    return { city: m[2].trim(), state: '', postal: m[1] }
  }

  /** `YYYY-MM` (as the apps keep it), `MM/YY` or `MM/YYYY` → [YYYY, MM]. */
  function expiry(s) {
    let m = /^(\d{4})-(\d{1,2})/.exec(s)
    if (m) return [m[1], m[2].padStart(2, '0')]
    m = /^(\d{1,2})\s*\/\s*(\d{2}|\d{4})$/.exec(s)
    if (m) return [m[2].length === 2 ? `20${m[2]}` : m[2], m[1].padStart(2, '0')]
    return ['', '']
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
        return v.state ?? ''
      case 'postal-code':
        return v.postal ?? ''
      case 'country':
      case 'country-name':
        return v.country ?? ''
    }
    return ''
  }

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
    if (exact >= 0 || token !== 'cc-exp-month') return exact
    // "01 - January" and the like.
    return options.findIndex((o) => new RegExp(`^0?${Number(text)}\\b`).test(norm(o.text)))
  }

  return { classify, profile, value, option, KIND }
})()

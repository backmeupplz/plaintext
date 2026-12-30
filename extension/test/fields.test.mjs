// lib/fields.js under Node: `node --test extension/test`.
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import '../lib/fields.js'

const { classify, profile, value, option } = globalThis.plaintextFields
const input = (o) => ({ tag: 'input', type: 'text', autocomplete: '', name: '', id: '', label: '', placeholder: '', ...o })

test('autocomplete tokens win, with their qualifiers', () => {
  assert.equal(classify(input({ autocomplete: 'cc-number' })), 'cc-number')
  assert.equal(classify(input({ autocomplete: 'section-pay billing cc-exp' })), 'cc-exp')
  assert.equal(classify(input({ autocomplete: 'shipping postal-code' })), 'postal-code')
  assert.equal(classify(input({ autocomplete: 'home tel-national', type: 'tel' })), 'tel')
  // Marked for something that isn't ours, whatever it's called.
  assert.equal(classify(input({ autocomplete: 'username', name: 'email' })), null)
  assert.equal(classify(input({ autocomplete: 'one-time-code', name: 'cvv' })), null)
  // "off", or a made-up value, says nothing about what the field is.
  assert.equal(classify(input({ autocomplete: 'off', name: 'card_number' })), 'cc-number')
  assert.equal(classify(input({ autocomplete: 'nope', name: 'email' })), 'email')
  assert.equal(classify(input({ autocomplete: 'bday', name: 'email' })), null)
})

test('names, ids, labels and placeholders', () => {
  const cases = [
    [{ name: 'cardnumber', type: 'tel' }, 'cc-number'],
    [{ id: 'cc-num' }, 'cc-number'],
    [{ label: 'Card number' }, 'cc-number'],
    [{ name: 'cvc' }, 'cc-csc'],
    [{ label: 'Security code' }, 'cc-csc'],
    [{ name: 'exp_month' }, 'cc-exp-month'],
    [{ name: 'exp-year' }, 'cc-exp-year'],
    [{ placeholder: 'MM / YY' }, 'cc-exp'],
    [{ name: 'expiry' }, 'cc-exp'],
    [{ label: 'Name on card' }, 'cc-name'],
    [{ name: 'first_name' }, 'given-name'],
    [{ name: 'lastName' }, 'family-name'],
    [{ name: 'surname' }, 'family-name'],
    [{ name: 'email', type: 'email' }, 'email'],
    [{ name: 'contact', type: 'email' }, 'email'],
    [{ label: 'Phone number', type: 'tel' }, 'tel'],
    [{ name: 'address2' }, 'address-line2'],
    [{ name: 'address' }, 'street-address'],
    [{ name: 'zip' }, 'postal-code'],
    [{ name: 'city' }, 'address-level2'],
    [{ name: 'state' }, 'address-level1'],
    [{ name: 'country', tag: 'select', type: undefined }, 'country'],
    [{ name: 'company' }, 'organization'],
    [{ name: 'name' }, 'name'],
    [{ name: 'full_name' }, 'name'],
    [{ name: 'username' }, null],
    [{ name: 'search' }, null],
    [{ name: 'promo' }, null],
    // A card's other fields named after the card: never its number.
    [{ name: 'credit_card[verification_value]' }, 'cc-csc'],
    [{ name: 'credit_card_cvv' }, 'cc-csc'],
    [{ name: 'credit_card[expiry]' }, 'cc-exp'],
    [{ name: 'credit_card_exp_month' }, 'cc-exp-month'],
    [{ name: 'creditCardExpYear' }, 'cc-exp-year'],
    [{ name: 'credit_card_name' }, 'cc-name'],
    [{ name: 'credit_card' }, 'cc-number'],
    [{ name: 'credit_card_number' }, 'cc-number'],
    // Codes and numbers that aren't a card's.
    [{ name: 'verification_code' }, null],
    [{ name: 'gift_card_code' }, null],
    [{ name: 'giftcard_number' }, null],
    [{ name: 'pan_number' }, null],
    [{ name: 'website_address' }, null],
    [{ name: 'sms_code' }, null],
    // Another card or a date of birth, wherever it says so: in the label or placeholder too.
    [{ name: 'card_number', label: 'Gift card number' }, null],
    [{ name: 'cc_number', label: 'Gift card' }, null],
    [{ name: 'loyalty_card_number' }, null],
    [{ name: 'membership_card_number' }, null],
    [{ name: 'card_no', label: 'Library card number' }, null],
    [{ name: 'id_card_number' }, null],
    [{ name: 'expiry', label: 'Expiry date of your ID card' }, null],
    [{ name: 'birth_month', placeholder: 'MM' }, null],
    [{ name: 'dob_year', placeholder: 'YYYY' }, null],
    [{ name: 'member_email', type: 'email' }, 'email'],
    [{ name: 'membership_email', type: 'email' }, 'email'],
    [{ name: 'cardnumber', label: 'Card number (credit, debit or gift card)' }, 'cc-number'],
    [{ name: 'card_number', label: 'Card number. Earn rewards on every order' }, 'cc-number'],
    [{ name: 'f42', label: 'Card number (credit, debit or gift card)' }, 'cc-number'],
    [{ name: 'card_number', label: 'Rewards number' }, null],
    [{ name: 'card_number', label: 'Loyalty number' }, null],
    [{ name: 'card_number', label: 'Member number' }, null],
    [{ name: 'payment[gift_card_number]' }, null],
    [{ id: 'payment-giftcard-number' }, null],
    [{ name: 'payment[voucher_card_number]' }, null],
    [{ name: 'payment_otp', label: 'Phone' }, null],
    [{ name: 'payment[sms_phone]' }, null],
    [{ name: 'q', label: 'Search payments by email' }, null],
    [{ name: 'gc', label: 'Gift card number (not for credit cards)' }, null],
    [{ name: 'lc', label: 'Loyalty card number (accredited stores)' }, null],
    [{ name: 'm', label: 'Date of birth (for payment checks)', placeholder: 'MM' }, null],
    [{ name: 'payment_card_number' }, 'cc-number'],
    [{ name: 'gc', label: 'Store credit / gift card number' }, null],
    [{ name: 'redeem', label: 'Account credit or gift card number' }, null],
    [{ name: 'redeem', label: 'Apply store credit or gift card code' }, null],
    [{ name: 'gc', label: 'No credit card? Enter a gift card number' }, null],
    [{ name: 'gc', label: 'Not paying by credit card? Gift card number' }, null],
    [{ name: 'card_number', label: 'Health insurance card number' }, null],
    [{ name: 'f1', label: 'Credit card or gift card number' }, 'cc-number'],
    [{ name: 'f2', label: 'Debit, credit or store card number' }, 'cc-number'],
    // Line 1 of a street is line 1.
    [{ name: 'address_line1' }, 'address-line1'],
    [{ name: 'street1' }, 'address-line1'],
  ]
  for (const [f, want] of cases) assert.equal(classify(input(f)), want, JSON.stringify(f))
  // Never a password, a checkbox or a hidden field, whatever it's called.
  for (const type of ['password', 'hidden', 'checkbox', 'radio', 'submit']) assert.equal(classify(input({ type, name: 'card_number' })), null, type)
})

test("an item's values: cards, identities, and nothing else", () => {
  const card = {
    kind: 'card',
    sections: [{ fields: [
      { label: 'Cardholder name', type: 'text', value: 'Alice Example' },
      { label: 'Type', type: 'card_type', value: 'Visa' },
      { label: 'Number', type: 'card_number', value: '4111 1111-1111 1111' },
      { label: 'Verification number', type: 'concealed', value: '123' },
      { label: 'Expiry date', type: 'month_year', value: '2029-07' },
      { label: 'Valid from', type: 'month_year', value: '2024-01' },
      { label: 'PIN', type: 'concealed', value: '9876' },
      { label: 'Address', type: 'address', value: '1 Main St\nSpringfield, IL 62701\nUSA' },
    ] }],
  }
  const p = profile(card)
  // Its holder and billing address, for the form around the card's fields.
  const holder = { name: 'Alice Example', given: 'Alice', family: 'Example', street: '1 Main St', full: '1 Main St\nSpringfield, IL 62701\nUSA', line2: '', city: 'Springfield', state: 'IL', postal: '62701', country: 'USA' }
  assert.deepEqual(p, { kind: 'card', holder, values: { ...holder, number: '4111111111111111', csc: '123', month: '07', year: '2029', type: 'Visa' } })
  assert.ok(!JSON.stringify(p).includes('9876'), 'never the PIN')
  // An expiry in any style a card or a person writes one, as older apps kept what was typed (mirrors ffi/src/fill.rs).
  const exp = (value) => ((v) => [v.year, v.month])(profile({ kind: 'card', sections: [{ fields: [{ label: 'expiry date', value }] }] }).values)
  for (const s of ['7/31', '07/31', '07 / 2031', '7.2031', '07-31', '2031-07', '2031/7', '2031-07-31', '2031-7-31', '2031-07-31T00:00:00Z', ' 07/2031 ', '07,31', '2031年7月', '２０３１-０７', '०७/३१', '٠٧/٢٠٣١']) assert.deepEqual(exp(s), ['2031', '07'], s)
  for (const s of ['七月 2029', '２０２９x０７', '12/2029x', '2029-', '13/29', '31/07/2031', '0731', '2031-071', '12/9999', '7/2/31']) assert.deepEqual(exp(s), ['', ''], s)

  const id = profile({
    kind: 'identity',
    sections: [
      { title: 'Identification', fields: [{ label: 'First name', value: 'Alice' }, { label: 'Last name', value: 'Example' }] },
      { title: 'Address', fields: [{ label: 'Address', type: 'address', value: '1 Main St' }, { label: 'City', value: 'Springfield' }, { label: 'Postal code', value: '62701' }] },
      { title: 'Contact', fields: [{ label: 'Email', type: 'email', value: 'alice@example.com' }, { label: 'Phone', type: 'phone', value: '+1 555 0100' }] },
    ],
  })
  assert.equal(id.kind, 'identity')
  assert.equal(id.values.name, 'Alice Example')
  assert.equal(id.values.street, '1 Main St')
  assert.equal(id.values.city, 'Springfield')
  assert.equal(id.values.tel, '+1 555 0100')
  // One line, no city beside it: the street is its first part, and a box for the whole address takes all of it.
  const line = profile({ kind: 'identity', sections: [{ fields: [{ label: 'Address', type: 'address', value: '1 Main St, Springfield, IL, 62701, US' }] }] }).values
  assert.equal(line.street, '1 Main St')
  assert.equal(value('street-address', line, { tag: 'input' }), '1 Main St')
  assert.equal(value('street-address', line, { tag: 'textarea' }), '1 Main St, Springfield, IL, 62701, US')
  assert.equal(value('address-line1', line), '1 Main St')
  // Its other parts too, as a card imported from 1Password keeps them, a line break in the street included.
  const parts = (a) => [a.street, a.line2, a.city, a.state, a.postal, a.country]
  assert.deepEqual(parts(line), ['1 Main St', '', 'Springfield', 'IL', '62701', 'US'])
  // The Identity template's one Address field on several lines, as the apps edit it.
  const multi = (text) => profile({ kind: 'identity', sections: [{ fields: [{ label: 'Address', type: 'address', value: text }] }] }).values
  const us = multi('1 Main St\nSpringfield, IL 62701\nUSA')
  assert.deepEqual([us.street, us.line2, us.city, us.state, us.postal, us.country], ['1 Main St', '', 'Springfield', 'IL', '62701', 'USA'])
  assert.equal(value('street-address', us, { tag: 'input' }), '1 Main St')
  assert.equal(value('street-address', us, { tag: 'textarea' }), '1 Main St\nSpringfield, IL 62701\nUSA')
  const de = multi('2 Work Rd\r\nApt 4\r\n62702 Springfield\r\nGermany')
  assert.deepEqual([de.street, de.line2, de.city, de.state, de.postal, de.country], ['2 Work Rd', 'Apt 4', 'Springfield', '', '62702', 'Germany'])
  assert.equal(value('street-address', de, { tag: 'input' }), '2 Work Rd, Apt 4')
  // The same as core/src/address.rs reads them (`reads_an_address`).
  for (const [text, want] of [
    ['510 Townsend St, San Francisco, California, 94103, us', ['510 Townsend St', '', 'San Francisco', 'California', '94103', 'us']],
    ['1 Main St\nApt 4, Springfield, IL, 62701, us', ['1 Main St', 'Apt 4', 'Springfield', 'IL', '62701', 'us']],
    ['1 Main St, Rear flat, Springfield, 62701', ['1 Main St', 'Rear flat', 'Springfield', '', '62701', '']],
    ['55 Water St, Vancouver, BC, V6B1A1, ca', ['55 Water St', '', 'Vancouver', 'BC', 'V6B1A1', 'ca']],
    ['10 Downing St\nLondon\nSW1A 2AA', ['10 Downing St', '', 'London', '', 'SW1A 2AA', '']],
    ['1 Hauptstr, D-10115 Berlin', ['1 Hauptstr', '', 'Berlin', '', '10115', 'Germany']],
    ['1 Ring, CH-3000 Bern', ['1 Ring', '', 'Bern', '', '3000', 'CH']],
  ]) assert.deepEqual(parts(multi(text)), want, text)
  // No town to tell: only the street, nothing guessed.
  assert.deepEqual([multi('1 Main St, Springfield, USA').street, multi('1 Main St, Springfield, USA').city], ['1 Main St', ''])
  // A street with a long house number isn't taken for the town; two lines that read as towns guess nothing. Dutch
  // postcodes, a "D-" prefix.
  const acme = multi('Acme Inc\n1600 Amphitheatre Pkwy\nMountain View, CA 94043\nUSA')
  assert.deepEqual([acme.street, acme.line2, acme.city, acme.postal, acme.country], ['Acme Inc', '1600 Amphitheatre Pkwy', 'Mountain View', '94043', 'USA'])
  assert.equal(multi('1 Main St\n10115 Berlin\n80331 Munich').city, '')
  const nl = multi('Keizersgracht 1\n1015 CJ Amsterdam\nNetherlands')
  assert.deepEqual([nl.city, nl.postal, nl.country], ['Amsterdam', '1015 CJ', 'Netherlands'])
  const berlin = multi('Hauptstr. 5\nD-10115 Berlin')
  assert.deepEqual([berlin.city, berlin.postal, berlin.country], ['Berlin', '10115', ''])
  // A street with a long house number isn't a town.
  assert.deepEqual(['Unit 5\n1200 Market Street\nUSA', '1 Main St\n1234 NE Broadway'].map((t) => multi(t).city), ['', ''])
  // Two lines after the town: no country guessed. The item's own City wins over the address's lines.
  assert.equal(multi('1 Main St\nSpringfield, 62701\nIllinois\nUSA').country, '')
  const own = profile({ kind: 'identity', sections: [{ fields: [{ label: 'Address', value: '1 Main St\nSpringfield, IL 62701' }, { label: 'City', value: 'Shelbyville' }] }] }).values
  assert.deepEqual([own.street, own.city, own.postal, own.state], ['1 Main St', 'Shelbyville', '', ''])
  assert.equal(profile({ kind: 'login', username: 'a', password: 'b' }), null)
  assert.equal(profile({ kind: 'passport', sections: [] }), null)
})

test("a card's holder: billing fields only, and never over or into what the person typed", () => {
  const { billing, changes, holder, along } = globalThis.plaintextFields
  const takes = (f) => billing(classify(input(f)), input(f))
  for (const f of [{ autocomplete: 'billing postal-code' }, { autocomplete: 'given-name' }, { name: 'zip' }, { name: 'address1', label: 'Billing address (if not your shipping address)' }]) assert.ok(takes(f), JSON.stringify(f))
  for (const f of [{ autocomplete: 'shipping address-line1' }, { name: 'shipping_city' }, { name: 'a', label: 'Delivery address' }, { autocomplete: 'email' }, { autocomplete: 'tel' }, { autocomplete: 'organization' }, { autocomplete: 'cc-name' }]) assert.ok(!takes(f), JSON.stringify(f))

  const f = (token, text, had = '', o = {}) => ({ token, text, had, ...o })
  const filled = (...fields) => holder(fields).map((x) => x.token)
  assert.deepEqual(filled(f('name', 'Alice'), f('address-line1', '1 Main St'), f('address-line2', ''), f('postal-code', '62701')), ['name', 'address-line1', 'postal-code'])
  // Any part of an address typed keeps all of theirs, also a part the card has nothing for; the name goes in all the same.
  assert.deepEqual(filled(f('given-name', 'Alice'), f('address-line1', '1 Main St'), f('address-line2', '', 'Flat 2'), f('country', 'Germany', 'US', { list: true })), ['given-name'])
  assert.deepEqual(filled(f('given-name', 'Alice', 'Bob'), f('family-name', 'Example'), f('postal-code', '62701')), ['postal-code'])
  // What the page chose for the country, and what the card picked before put there, give way.
  assert.deepEqual(filled(f('address-line1', '1 Main St', '2 Work Rd', { ours: '2 Work Rd' }), f('country', 'Germany', 'United States')), ['address-line1', 'country'])
  // What that card had and this one doesn't is emptied, a menu's too, but nothing else, and nothing for a card with no address.
  const last = (token, text, had, o = {}) => f(token, text, had, { ours: had, ...o })
  assert.deepEqual(filled(last('address-line1', '2 Work Rd', '1 Main St'), last('address-line2', '', 'Apt 4'), last('address-level1', '', 'IL', { list: true }), f('country', '', 'US', { list: true })), ['address-line1', 'address-line2', 'address-level1'])
  assert.deepEqual(filled(last('address-line1', '2 Work Rd', '1 Main St'), last('address-line2', '', 'Flat 2', { ours: 'Apt 4' })), [])
  assert.deepEqual(filled(last('name', 'Bob', 'Alice'), last('address-line1', '', '1 Main St'), last('address-line2', '', 'Apt 4')), ['name'])
  // An identity with only a name and an email leaves the card's address there.
  assert.deepEqual(changes([last('name', 'Bob', 'Alice'), last('email', '', 'a@example.com'), last('address-line1', '', '1 Main St')]).map((x) => x.token), ['name', 'email'])
  assert.equal(option('address-level1', '', [{ value: 'IL', text: 'Illinois' }]), -1)
  // A form drawn anew gets again only what went in: the address, say, but no name where the person typed theirs.
  const went = holder([f('given-name', 'Alice', 'Bob'), f('country', 'Germany')])
  assert.ok(along('postal-code', went) && !along('family-name', went))
})

test("a card's address in separate fields, as the editors make it", () => {
  const fields = (street, city) => [['Street address', street], ['Apartment', 'Apt 4'], ['City', city], ['State', 'Illinois'], ['Postal code', '62701'], ['Country', 'USA']].map(([label, value]) => ({ label, type: 'text', value }))
  const card = (street) => profile({ kind: 'card', sections: [{ fields: [{ label: 'Cardholder name', type: 'text', value: 'Alice Example' }] }, { title: 'Billing address', fields: fields(street, 'Springfield') }, { title: 'Work', fields: fields('2 Work Rd', 'Shelbyville') }] }).values
  const v = card('1 Main St, Rear')
  assert.deepEqual([v.street, v.line2, v.city, v.state, v.postal, v.country], ['1 Main St, Rear', 'Apt 4', 'Springfield', 'Illinois', '62701', 'USA'])
  assert.equal(value('street-address', v, { tag: 'textarea' }), '1 Main St, Rear\nApt 4\nSpringfield, Illinois 62701\nUSA')
  assert.deepEqual([value('address-level1', v, { maxLength: 2 }), value('country', v, { maxLength: 2 }), value('country', v)], ['IL', 'US', 'USA'])
  // One with no street yet doesn't take another's.
  assert.deepEqual([card('').street, card('').city], ['2 Work Rd', 'Shelbyville'])
  // Postcodes with letters, as core/src/address.rs reads them.
  const town = (text) => ((a) => [a.city, a.state, a.postal, a.country])(profile({ kind: 'card', sections: [{ fields: [{ label: 'Address', type: 'address', value: text }] }] }).values)
  assert.deepEqual(town('55 Water St\nVancouver, BC V6B 1A1\nCanada'), ['Vancouver', 'BC', 'V6B 1A1', 'Canada'])
  assert.deepEqual(town('55 Water St\nVancouver BC V6B 1A1'), ['Vancouver', 'BC', 'V6B 1A1', ''])
  assert.deepEqual(town('10 Downing St\nLondon SW1A 2AA\nUK'), ['London', '', 'SW1A 2AA', 'UK'])
})

test("menus of countries and states, by any name or code", () => {
  const { option } = globalThis.plaintextFields
  const menu = (...o) => o.map((x) => (Array.isArray(x) ? { value: x[0], text: x[1] } : { value: x, text: x }))
  assert.equal(option('country', 'USA', menu(['', 'Country'], ['GB', 'United Kingdom'], ['US', 'United States'])), 2)
  assert.equal(option('country', 'usa', menu(['840', 'United States of America'])), 0)
  assert.equal(option('country-name', 'Germany', menu(['FR', 'France'], ['DE', 'Deutschland'])), 1)
  assert.equal(option('country', 'Turkey', menu(['1', 'Türkiye'])), 0)
  assert.equal(option('country', 'Bosnia and Herzegovina', menu(['1', 'Bosnia & Herzegovina'])), 0)
  assert.equal(option('country', 'Narnia', menu(['', 'Country'], ['US', 'United States'])), -1)
  assert.equal(option('address-level1', 'IL', menu(['13', 'Indiana'], ['14', 'Illinois'])), 1)
  assert.equal(option('address-level1', 'British Columbia', menu('AB', 'BC')), 1)
  assert.equal(option('address-level1', 'Bavaria', menu('AB', 'BC')), -1)
  // The core's lists (core/src/address.rs) are these: the names the browser knows, and the two kept here.
  const rust = readFileSync(new URL('../../core/src/address.rs', import.meta.url), 'utf8')
  const table = (name) => new RegExp(`const ${name}: &str = "([^"]*)"`).exec(rust)[1].replace(/\\\n\s*/g, '').split('|')
  const ours = (name) => [...new RegExp(`const ${name} =\n((?: +'.*\n)+)`).exec(readFileSync(new URL('../lib/fields.js', import.meta.url), 'utf8'))[1].matchAll(/'([^']*)'/g)].map((m) => m[1]).join('').split('|')
  for (const name of ['COUNTRY_ALSO', 'STATES']) assert.deepEqual(ours(name), table(name))
  assert.equal(table('COUNTRIES').length, 250)
  for (const x of table('COUNTRIES')) for (const s of [x.slice(0, 2), x.slice(3)]) assert.equal(option('country', s, menu([x.slice(0, 2), '']) ), 0, x)
})

test('values take the shape the field asks for', () => {
  const v = { month: '07', year: '2029', name: 'Alice B Example', street: '1 Main St', line2: 'Apt 2' }
  assert.equal(value('cc-exp', v, { placeholder: 'MM/YY' }), '07/29')
  assert.equal(value('cc-exp', v, { placeholder: 'MM / YYYY' }), '07 / 2029')
  assert.equal(value('cc-exp', v, { maxLength: 7 }), '07/2029')
  assert.equal(value('cc-exp', v, { placeholder: 'MM / YY', maxLength: 5 }), '07/29')
  assert.equal(value('cc-exp', v, { placeholder: 'MM / YY', maxLength: -1 }), '07 / 29')
  assert.equal(value('cc-exp', v, { placeholder: 'MM / YYYY', maxLength: 7 }), '07/2029')
  assert.equal(value('cc-exp', v, { type: 'month' }), '2029-07')
  assert.equal(value('cc-exp-year', v, { maxLength: 2 }), '29')
  assert.equal(value('cc-exp-year', v, {}), '2029')
  assert.equal(value('cc-given-name', v), 'Alice')
  assert.equal(value('cc-family-name', v), 'B Example')
  assert.equal(value('street-address', v, { tag: 'textarea' }), '1 Main St\nApt 2')
  assert.equal(value('cc-exp', { month: '', year: '' }), '')
})

test('select options', () => {
  const months = [{ value: '', text: 'Month' }, ...Array.from({ length: 12 }, (_, i) => ({ value: String(i + 1), text: `${String(i + 1).padStart(2, '0')} - ${['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'][i]}` }))]
  assert.equal(option('cc-exp-month', '07', months), 7)
  assert.equal(option('cc-exp-month', '07', [{ value: 'jan', text: 'January' }, { value: 'jul', text: 'July' }]), 1)
  assert.equal(option('cc-exp-year', '2029', [{ value: '28', text: '28' }, { value: '29', text: '29' }]), 1)
  assert.equal(option('country', 'Germany', [{ value: 'DE', text: 'Germany' }]), 0)
  // Card types by any name the network goes by (as core/src/card.rs `menus`).
  const pick = (type, texts) => texts[option('cc-type', type, texts.map((text) => ({ value: '', text })))] ?? null
  const shop = ['Select…', 'AMEX', 'Diners', 'MasterCard', 'VISA', 'Visa Electron', 'China UnionPay', 'Ru-Pay']
  assert.equal(pick('Visa', shop), 'VISA')
  assert.equal(pick('visa electron', shop), 'Visa Electron')
  assert.equal(pick('Mastercard', shop), 'MasterCard')
  assert.equal(pick('American Express', shop), 'AMEX')
  assert.equal(pick('Diners Club', shop), 'Diners')
  assert.equal(pick('UnionPay', shop), 'China UnionPay')
  assert.equal(pick('Chase Visa Signature', shop), 'VISA')
  assert.equal(pick('JCB', shop), null)
  assert.equal(pick('mc', ['VI', 'MC', 'AX']), 'MC')
  assert.equal(pick('Visa', ['Visa credit', 'Visa debit', 'Mastercard']), null)
  assert.equal(pick('Visa', ['Visa / Mastercard', 'American Express']), null)
  assert.equal(option('cc-type', 'American Express', [{ value: 'visa', text: 'A' }, { value: 'american-express', text: 'B' }]), 1)
  assert.equal(option('country', 'Narnia', [{ value: 'DE', text: 'Germany' }]), -1)
})

test('colours: computed rgb() read, composited, and their contrast', () => {
  const { rgba, over, contrast } = globalThis.plaintextFields
  assert.deepEqual(rgba('rgb(255, 255, 255)'), [255, 255, 255, 1])
  assert.deepEqual(rgba('rgba(0, 0, 0, 0.5)'), [0, 0, 0, 0.5])
  assert.deepEqual(rgba('rgb(1 2 3 / 40%)'), [1, 2, 3, 0.4])
  // Other colour spaces are left to the canvas.
  assert.equal(rgba('oklch(0.5 0.1 20)'), null)
  assert.equal(rgba('color(display-p3 1 1 1)'), null)
  assert.deepEqual(over([0, 0, 0, 0.5], [255, 255, 255, 1]), [127.5, 127.5, 127.5, 1])
  assert.equal(contrast([0, 0, 0, 1], [255, 255, 255, 1]), 21)
  assert.equal(contrast([255, 255, 255, 1], [255, 255, 255, 1]), 1)
  // Near-white on white can't be read; grey on white can.
  assert.ok(contrast([240, 240, 240, 1], [255, 255, 255, 1]) < 1.5)
  assert.ok(contrast([150, 150, 150, 1], [255, 255, 255, 1]) > 1.5)
})

test("an edit is the person's only when it put in just what the browser said, at the end", () => {
  const { edited } = globalThis.plaintextFields
  const at = (before, data, type = 'insertText', o = {}) => ({ before, data, start: before.length, end: before.length, clean: true, type, ...o })
  assert.ok(edited(at('', 'a'), 'a'))
  assert.ok(edited(at('abc', 'd'), 'abcd'))
  assert.ok(edited(at('abc', 'de', 'insertFromPaste'), 'abcde'))
  assert.ok(edited(at('abc', '', 'deleteContentBackward'), 'ab'))
  assert.ok(edited(at('ab😀', '', 'deleteContentBackward'), 'ab'))
  assert.ok(edited(at('abc def', '', 'deleteWordBackward'), 'abc '))
  assert.ok(edited(at('wxyz', 'p', 'insertText', { start: 0, clean: false }), 'p'))
  assert.ok(edited(at('ab', 'か', 'insertCompositionText', { base: 'ab' }), 'abか'))
  // An email field, which has no caret to tell.
  const none = { start: null, end: null }
  assert.ok(edited(at('', 'a', 'insertText', none), 'a'))
  assert.ok(edited(at('ab', 'c', 'insertText', none), 'abc'))
  assert.ok(edited(at('ab', 'c', 'insertText', { ...none, clean: false }), 'c'))
  assert.ok(edited(at('abc', '', 'deleteContentBackward', none), 'ab'))
  assert.ok(!edited(at('ab', 'c', 'insertText', none), 'cab'))
  assert.ok(!edited(at('ab', 'c', 'insertText', { ...none, clean: false }), 'abc'))
  // The page put something in around it, kept what it planted, or moved the caret so the person's text lands elsewhere.
  assert.ok(!edited(at('abc', 'd'), 'abcXd'))
  assert.ok(!edited(at('', 'd'), 'EvilPassword'))
  assert.ok(!edited(at('EvilPasswor', 'd', 'insertText', { start: 0, clean: false }), 'EvilPassword'))
  assert.ok(!edited(at('EvilPasswor', 'd', 'insertText', { clean: false }), 'EvilPassword'))
  assert.ok(!edited(at('abc', 'd', 'insertText', { start: 0, end: 0 }), 'dabc'))
  assert.ok(!edited(at('abc', 'd'), 'dabc'))
  assert.ok(!edited(at('mysecret', '', 'deleteContentBackward', { start: 2 }), 'my'))
  assert.ok(!edited(at('mysecret', '', 'deleteContentBackward'), 'mysecr'))
  assert.ok(!edited(at('ab', 'か', 'insertCompositionText', { base: null }), 'abか'))
})

test('a button that moves a sign-in on, in twenty-one languages, and never one that goes another way', () => {
  const { movesOn, signingUp, signsIn } = globalThis.plaintextFields
  for (const s of ['Next', 'Proceed', 'Let’s go', "Let's go", 'Sign in', 'Log in', 'Continue', 'Verify', 'Submit form', 'Weiter', 'Anmelden', 'Se connecter', 'Suivant', 'Iniciar sesión', 'Siguiente', 'Próximo', 'Accedi', 'Volgende', 'Zaloguj się', 'Далее', 'Войти', 'Продолжить', 'Увійти', 'Далі', '登录', '登 录', '下一步', 'ログイン', '次へ', '로그인', '다음', 'Giriş yap', 'Devam et', 'Abschicken', 'Log ind', 'Fortsæt', 'Logg inn', 'Logga in', 'Nastavi', 'Prijava', 'Пријави се', 'Belépés', 'Tovább', 'כניסה', 'המשך', 'Kirish', 'Sign up / Log in', 'Log in or register', 'Sign Up or Log In', 'Registrieren oder anmelden', 'Log in to Humana', 'Sign in to Human Resources', 'Log in to UptimeRobot', 'Sign in to Gemini', 'Log in to Mentor', 'Log in to Drugs.com', 'Log in to Platinum', 'Log in to Andrea', 'Weiter gemeinsam'])
    assert.ok(movesOn(s), s)
  for (const s of ['Forgot password?', 'Create account', 'Sign in with Google', 'Next step: pay', 'Nextcloud', 'Signing', 'Konto löschen', 'Weiter mit Google', 'Weiter zur Kasse', 'Passwort vergessen', 'Créer un compte', 'Continuer avec Apple', 'Continuar con Apple', 'Continuar com Google', 'Doorgaan met Google', 'Удалить аккаунт', 'Подтвердить', 'Забыли пароль?', 'Продолжить через Google', 'Pagar', 'Zapłać', '登录/注册', '微信登录', '继续支付', '新規登録', '続行して支払う', '회원가입', '계속 결제', 'Devam et ve öde', 'Google ile devam et', '确认删除', 'Verify you’re human', 'Verify you are not a robot', 'Glemt adgangskode', 'Log ind med MitID', 'Logga in med BankID', 'Fortsæt til betaling', 'Nastavi preko Googlea', 'Prijava problema', 'Belépés Google-fiókkal', 'Belépés Facebookkal', 'כניסה באמצעות Google', 'Google bilan kirish', 'Kirish Telegram orqali', 'Sign up', 'Sign up or learn more', 'Sign up with Google / Log in', 'Join or create a team', 'Verify I am human', 'Verify human', 'Verificar que eres humano',
    'Nastavi s brisanjem', 'Nastavi na plaćanje', 'Nastavi na blagajnu', 'Nastavi i plati', 'Настави са брисањем', 'Настави на плаћање', 'Настави на благајну', 'Folytatás és törlés', 'Tovább a megrendeléshez', 'Tovább az átutaláshoz', 'Tovább a pénztárhoz', 'Tovább a megszüntetéshez', 'Tovább a fizetéshez', 'המשך למחיקת החשבון', 'המשך לקופה', 'המשך לקנייה', 'המשך לסגירת החשבון', 'המשך לתשלום', 'Fortsätt till kassan', 'Fortsätt avsluta konto', 'Fortsätt och betala', 'Fortsæt opsigelse', 'Fortsæt og slet', 'Fortsett og slett', 'Fortsett til betaling', 'Davom etish va to‘lov', 'Davom etish va o‘chirish'])
    assert.ok(!movesOn(s), s)
  assert.ok(signsIn('Вход в аккаунт') && signsIn('Anmeldung') && signsIn('Sign in to GitHub') && !signsIn('Design'))
  assert.ok(signingUp('Регистрация') && signingUp('Créer un compte') && signingUp('Sign up') && !signingUp('Sign in'))
})

test('one line that signs in or up, a password being chosen, and a field that says it takes a username', () => {
  const { signsInOrUp, newPassword, saysUsername, saysEitherName, saysNotUsername, saysAppCode } = globalThis.plaintextFields
  for (const s of ['Sign in or create an account', 'Log In/Sign Up', 'Login or Sign Up', 'Create an account or sign in', '登录/注册']) assert.ok(signsInOrUp(s), s)
  for (const s of ['Create your account. Have one? Sign in', 'Create your account. Already a member: log in', 'Sign in', 'Sign up']) assert.ok(!signsInOrUp(s), s)
  for (const s of ['Reset your password', 'Choose a password', 'Create your new password', 'Passwort zurücksetzen', 'Nouveau mot de passe']) assert.ok(newPassword(s), s)
  for (const s of ['Password', 'Enter your password', 'Welcome back', 'Login']) assert.ok(!newPassword(s), s)
  for (const s of ['Username', 'User ID', 'Login ID', 'Email or phone', 'Email address', 'Benutzername', 'Identifiant', 'Usuario', 'Логин']) assert.ok(saysUsername(s), s)
  for (const s of ['Username or email', 'Email or username', 'Email address or username', 'Benutzername oder E-Mail', 'ユーザー名またはメールアドレス']) assert.ok(saysEitherName(s), s)
  for (const s of ['Email', 'Username', 'Your email address', 'Search by username or email', 'Invite by username or email']) assert.ok(!saysEitherName(s), s)
  for (const s of ['Search users', 'Workspace URL', 'Email for our newsletter', 'Password', 'First name', 'Phone number']) assert.ok(!saysUsername(s), s)
  for (const s of ['Search users', '검색어를 입력하세요', 'Ürün ara', '请输入关键词', 'キーワードを入力']) assert.ok(saysNotUsername(s), s)
  for (const s of ['Parola', 'Müşteri numarası', '아이디', 'ログインID', 'Demo Bank ID', 'User code', 'Código de cliente', 'Codice utente']) assert.ok(!saysNotUsername(s), s)
  // AWS's label for it in each of its languages, and others' words.
  for (const s of ['MFA code Enter code', 'MFA-Code', 'Código de MFA', 'Code\u00a0MFA', 'Codice MFA', 'MFA コード', 'MFA 코드', 'Código MFA', 'MFA 代码', 'MFA 代碼', 'Kode MFA', 'MFA kodu', 'Two-factor authentication code', '2FA code', 'Authenticator code', 'Two-factor authentication token', 'Two-factor (2FA) authentication token', 'TOTP authentication token', 'Client portal MFA code']) assert.ok(saysAppCode(s) && saysNotUsername(s), s)
  for (const s of ['Verification code', 'MFA code sent to your phone', '2FA recovery code', 'Authentication', 'Security code', 'Promo code', 'Username', 'Password']) assert.ok(!saysAppCode(s), s)
  // Nor a recovery code, one sent some other way, or a program's token; and a username goes in none of them.
  for (const s of ['Code de récupération 2FA', 'Código de recuperación 2FA', '2FA-Wiederherstellungscode oder Code', 'MFA リカバリーコード', 'Código 2FA enviado a tu correo', '2FA emergency code', '2FA scratch code', 'Authentication token', 'API authentication token', '2FA secret token', 'Client authentication code', 'OAuth authentication code', 'Code de secours 2FA', 'Zapasowy kod 2FA', '2FA 备用代码', '2FA 短信验证码', '2FA 백업 코드', 'Код 2FA из СМС', 'E-posta 2FA kodu', 'Código 2FA de tu teléfono', '2FA-Code aus der Nachricht']) assert.ok(!saysAppCode(s) && saysNotUsername(s), s)
  for (const s of ['Verification code', 'Verifizierungscode', 'Código de verificación', '検証コード', '확인 코드', '验证码', 'Enter the 6-digit code']) assert.ok(saysNotUsername(s), s)
})

test('the networks have the spellings core/src/card.rs has', () => {
  const read = (path, from, to) => {
    const text = readFileSync(new URL(path, import.meta.url), 'utf8')
    return text.slice(text.indexOf(from), text.indexOf(to, text.indexOf(from)))
  }
  const words = (row) => [...row.matchAll(/["']([^"']+)["']/g)].map((m) => m[1])
  const core = [...read('../../core/src/card.rs', 'const SPELLINGS', '\n];').matchAll(/\("[^"]+", &(\[.*?\]), &(\[.*?\])\)/g)].map((m) => [words(m[1]), words(m[2])])
  const ours = [...read('../lib/fields.js', 'const NETWORKS', '\n  ]\n').matchAll(/\[(\[.*?\]), (\[.*?\])\]/g)].map((m) => [words(m[1]), words(m[2])])
  assert.equal(core.length, 16)
  assert.deepEqual(ours, core)
})

test("a site's own way in with a passkey, and not one that makes or explains them", () => {
  const { passkeyWay } = globalThis.plaintextFields
  for (const s of ['Sign in with a passkey', 'Use passkey', 'Continue with passkey', 'Passkey', 'Mit Passkey anmelden', 'Se connecter avec une clé d’accès', 'Iniciar sesión con llave de acceso', 'Войти с ключом доступа', 'パスキーでログイン', '使用通行密钥登录'])
    assert.ok(passkeyWay(s), s)
  for (const s of ['Create a passkey', 'Add passkey', 'Manage passkeys', 'What are passkeys?', 'Learn more about passkeys', 'Passkey erstellen', 'Créer une clé d’accès', 'パスキーを作成', 'Sign in', `Sign in with a passkey ${'and more '.repeat(9)}`])
    assert.ok(!passkeyWay(s), s)
})

test("a site's button for signing in with another account, by whose it is, and nothing else that names one (#1969)", () => {
  const { signInWay, WAYS } = globalThis.plaintextFields
  // The names the apps offer to pick are the ones known on a page.
  const rust = readFileSync(new URL('../../core/src/signin.rs', import.meta.url), 'utf8')
  assert.deepEqual(WAYS, JSON.parse(/PROVIDERS: &\[&str\] = &(\[.*?\]);/.exec(rust)[1]))
  for (const [s, want] of [
    ['Sign in with Google', 'Google'], ['Continue with your Google account', 'Google'], ['Log in with GitHub', 'GitHub'], ['Sign up with Apple', 'Apple'], ['Continue with Microsoft 365', 'Microsoft'],
    ['Continue with X', 'X'], ['Log in with Twitter', 'X'], ['Continue with LinkedIn', 'LinkedIn'], ['Weiter mit Google', 'Google'], ['Mit Apple anmelden', 'Apple'], ['Continuer avec Google', 'Google'],
    ['Se connecter avec GitHub', 'GitHub'], ['Continuar con Google', 'Google'], ['Continuar com o Google', 'Google'], ['Accedi con Facebook', 'Facebook'], ['Doorgaan met Google', 'Google'], ['Войти через Google', 'Google'],
    ['Googleでログイン', 'Google'], ['Google로 계속하기', 'Google'], ['使用 Google 登录', 'Google'], ['Google ile devam et', 'Google'], ['Continue with GitHub (Microsoft)', 'GitHub'],
  ]) assert.equal(signInWay(s), want, s)
  for (const s of ['Google', 'GitHub', 'Sign in', 'Get it on Google Play', 'Download on the App Store', 'View on GitHub', 'Sign in to GitHub', 'Learn more about Sign in with Google', 'How to sign in with Apple', 'Follow us on Facebook', 'Continue with email', 'Mit Google registrieren', 'Weiter mit Google oder Apple', 'Continue with Googler', 'Continue with Apple Pay', 'Apple Payで続ける', 'Sign in with Amazon Pay', 'Continue with Google Authenticator', "Can't sign in with Google?", 'Sign in with GitHub Enterprise', `Sign in with Google ${'and more '.repeat(6)}`, ''])
    assert.equal(signInWay(s), null, s)
  // Settings that take that way off, and Italian's "Log in", which isn't Microsoft's Entra.
  for (const s of ['Disable Sign in with Google', 'Turn off login with Google', 'Remove sign in with Google', 'Unlink: Sign in with Apple', 'Déconnecter la connexion Google', 'Google-Anmeldung entfernen', 'Google連携ログインを解除', 'Deaktiver log ind med Google', 'Fjern logg inn med Google', 'Ta bort Logga in med Google', 'Isključi: Prijavi se putem Google', 'Google bejelentkezés kikapcsolása', 'הסר התחברות עם Google', '停用 Google 登录', 'Entkoppeln: mit Google anmelden', 'Entra']) assert.equal(signInWay(s, true), null, s)
  assert.deepEqual(['Entra con Google', 'Fazer login com o Google', 'Google ile oturum açın', 'Accedi con Microsoft', 'Sign in with Entra ID'].map((s) => signInWay(s)), ['Google', 'Google', 'Google', 'Microsoft', 'Microsoft'])
  // A button that says only the name, where the caller takes those. "X" closes something.
  assert.deepEqual(['Google', 'GitHub', 'Twitter', 'X', 'Google Maps'].map((s) => signInWay(s, true)), ['Google', 'GitHub', 'X', null, null])
  const { settles, signsOut } = globalThis.plaintextFields
  for (const s of ['Login & security', 'Login methods', 'Log in options', 'Account settings', 'Connected accounts', 'Sicherheit', 'Inloggning och säkerhet', 'Prijava i sigurnost', 'Bejelentkezés és biztonság', 'כניסה ואבטחה', 'Méthodes de connexion']) assert.ok(settles(s), s)
  for (const s of ['Sign in', 'Log in to your account', 'Connect to Acme', 'Welcome back', 'Connexion', 'Accedi', 'account login']) assert.ok(!settles(s), s)
  for (const [s, path] of [['Sign out'], ['Log out'], ['Abmelden'], ['Déconnexion'], ['Logga ut'], ['ログアウト'], ['', '/users/sign_out'], ['Kirjaudu ulos', '/logout']]) assert.ok(signsOut(s, path), s)
  for (const [s, path] of [['Sign in', '/login'], ['Google', '/auth/google'], ['Read our blog', '/blog/logoutage'], ['Déconnecter Google']]) assert.ok(!signsOut(s, path), s)
})

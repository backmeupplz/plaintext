// The language the web app, the extension's pages and its full view speak (UI.md "Languages"): the one chosen in
// Settings, else the first of the browser's languages Plaintext has, else English. Each language's strings are a
// module tools/i18n.py writes from i18n/<lang>.json, keyed by the English text, so a string nobody has translated
// yet, or one the core sends (an error's message), shows in English.
import EN from './i18n/en.js'

/** Every language, in its own words, in the order Settings lists them. */
export const LANGS = {
  en: 'English', ar: 'العربية', de: 'Deutsch', es: 'Español', fr: 'Français', hi: 'हिन्दी', id: 'Bahasa Indonesia',
  it: 'Italiano', ja: '日本語', ko: '한국어', nl: 'Nederlands', pl: 'Polski', 'pt-BR': 'Português (Brasil)',
  'pt-PT': 'Português (Portugal)', ru: 'Русский', sv: 'Svenska', th: 'ไทย', tr: 'Türkçe', uk: 'Українська',
  vi: 'Tiếng Việt', 'zh-Hans': '简体中文', 'zh-Hant': '繁體中文',
}
const KEY = 'plaintext-lang'

/** One of LANGS for a BCP 47 tag (`de-AT`, `zh-TW`, `pt`), or null. */
export function match(tag) {
  const t = String(tag).toLowerCase()
  if (t.startsWith('zh')) return /hant|-tw|-hk|-mo/.test(t) ? 'zh-Hant' : 'zh-Hans'
  if (t.startsWith('pt')) return /^pt-(pt|ao|mz|cv|gw|st|tl)/.test(t) ? 'pt-PT' : 'pt-BR'
  const base = t.split('-')[0] === 'in' ? 'id' : t.split('-')[0]
  return Object.hasOwn(LANGS, base) ? base : null
}

/** The language chosen in Settings, or null to follow the browser's. */
export function chosen() {
  try {
    const v = localStorage.getItem(KEY)
    return Object.hasOwn(LANGS, v ?? '') ? v : null
  } catch {
    return null
  }
}

/** Settings' choice (null: the browser's). The page reloads to speak it. */
export function choose(lang) {
  try {
    lang ? localStorage.setItem(KEY, lang) : localStorage.removeItem(KEY)
  } catch {}
  location.reload()
}

const WANTED = chosen() ?? (navigator.languages ?? [navigator.language]).map(match).find(Boolean) ?? 'en'
// Each language's module by a fixed name (AMO's review refuses an import of a computed one).
const LOAD = {
  ar: () => import('./i18n/ar.js'), de: () => import('./i18n/de.js'), es: () => import('./i18n/es.js'), fr: () => import('./i18n/fr.js'),
  hi: () => import('./i18n/hi.js'), id: () => import('./i18n/id.js'), it: () => import('./i18n/it.js'), ja: () => import('./i18n/ja.js'),
  ko: () => import('./i18n/ko.js'), nl: () => import('./i18n/nl.js'), pl: () => import('./i18n/pl.js'), 'pt-BR': () => import('./i18n/pt-BR.js'),
  'pt-PT': () => import('./i18n/pt-PT.js'), ru: () => import('./i18n/ru.js'), sv: () => import('./i18n/sv.js'), th: () => import('./i18n/th.js'),
  tr: () => import('./i18n/tr.js'), uk: () => import('./i18n/uk.js'), vi: () => import('./i18n/vi.js'), 'zh-Hans': () => import('./i18n/zh-Hans.js'),
  'zh-Hant': () => import('./i18n/zh-Hant.js'),
}
// A module that doesn't load (a deploy replacing it, the network) leaves the page in English rather than not starting.
const dict = WANTED === 'en' ? {} : await LOAD[WANTED]().then((m) => m.default, () => null)
/** The language the page speaks: English if that one's strings didn't load. */
export const LANG = dict ? WANTED : 'en'
/** A tag Intl takes (a browser can be set to `ja-JP-mac`, which it refuses). */
function valid(tag) {
  try {
    return Intl.getCanonicalLocales(tag).length > 0
  } catch {
    return false
  }
}
/** The locale dates and numbers are written in: the browser's own when it speaks this language (en-GB, de-AT), or
 *  when it speaks one Plaintext doesn't have and nothing was chosen (undefined: the browser's default); else LANG. */
export const LOCALE = (navigator.languages ?? [navigator.language]).find((l) => match(l) === LANG && valid(l)) ?? (chosen() ? LANG : undefined)
const number = new Intl.NumberFormat(LOCALE)
const plural = new Intl.PluralRules(LANG)
if (typeof document !== 'undefined') {
  document.documentElement.lang = LANG
  document.documentElement.dir = LANG === 'ar' ? 'rtl' : 'ltr'
}

/** `s` in this language, its `{name}`s filled from `vars`; `{n}` also picks the plural form. A var that is a DOM
 *  node makes it a list of strings and nodes, for el(). */
export function t(s, vars) {
  let v = (Object.hasOwn(dict ?? {}, s) && dict[s]) || (Object.hasOwn(EN, s) && EN[s]) || s
  if (typeof v === 'object') v = v[plural.select(Number(vars?.n))] ?? v.other
  if (!vars) return v
  const parts = v.split(/\{(\w+)\}/)
  if (!Object.values(vars).some((x) => typeof Node !== 'undefined' && x instanceof Node))
    return parts.map((p, i) => (i % 2 && Object.hasOwn(vars, p) ? show(vars[p]) : i % 2 ? `{${p}}` : p)).join('')
  return parts.map((p, i) => (i % 2 && Object.hasOwn(vars, p) ? show(vars[p]) : i % 2 ? `{${p}}` : p)).filter((p) => p !== '')
}
/** A label inside a sentence ("Copy password"): lowercase, but not German (nouns are capitalized) or an
 *  all-capitals word (PIN, URL), which lowercasing in Turkish would also misspell. */
export const lower = (s) => (LANG === 'de' ? s : s.replace(/\p{L}+/gu, (w) => (w.length > 1 && w === w.toLocaleUpperCase(LANG) ? w : w.toLocaleLowerCase(LANG))))
/** A var as it's shown: numbers with the locale's grouping (1,234), anything else as it is. */
const show = (v) => (typeof v === 'number' ? number.format(v) : typeof Node !== 'undefined' && v instanceof Node ? v : String(v))

/** A `date` or `month_year` field's value in the browser's own regional format, not the language chosen here: the apps keep
 *  `YYYY-MM-DD` and `YYYY-MM`. Anything else, another field's value too, as it is. */
export function dateText(type, value) {
  // An older Linux app's month: MM/YYYY.
  const iso = type === 'month_year' && value ? value.replace(/^(\d\d)\/(\d{4})$/, '$2-$1') : value
  const m = type === 'date' ? /^(\d{4})-(\d\d)-(\d\d)$/.exec(iso) : type === 'month_year' ? /^(\d{4})-(\d\d)$/.exec(iso) : null
  const d = m && new Date(Date.UTC(m[1], m[2] - 1, m[3] ?? 1))
  if (!d || d.toISOString().slice(0, iso.length) !== iso) return value
  return d.toLocaleDateString(undefined, { calendar: 'gregory', numberingSystem: 'latn', timeZone: 'UTC', year: 'numeric', month: '2-digit', day: m[3] && '2-digit' })
}

// The pages' own HTML: an element marked data-i18n gets its text (when it has no child elements) and its
// aria-label, title and placeholder in this language.
if (LANG !== 'en' && typeof document !== 'undefined')
  for (const e of document.querySelectorAll('[data-i18n]')) {
    if (!e.childElementCount && e.textContent.trim()) e.textContent = t(e.textContent.trim().replace(/\s+/g, ' '))
    for (const a of ['aria-label', 'title', 'placeholder']) if (e.hasAttribute(a)) e.setAttribute(a, t(e.getAttribute(a)))
  }

// Written by tools/i18n.py from i18n/*.json and tools/i18n-viewer.js: edit those, then run `python3 tools/i18n.py gen`.
// The share-link page's language (UI.md "Languages"): the one chosen in the web app's Settings on this site, else
// the first of the browser's languages Plaintext has, else English. Every language's strings are in this file, as
// the page has few. t() is extension/lib/i18n.js's.
const STRINGS = /*STRINGS*/{}
const LANGS = Object.keys(STRINGS)
const own = (o, k) => Object.prototype.hasOwnProperty.call(o, k) // not Object.hasOwn: older Safari opens share links too
function match(tag) {
  const t = String(tag).toLowerCase()
  if (t.startsWith('zh')) return /hant|-tw|-hk|-mo/.test(t) ? 'zh-Hant' : 'zh-Hans'
  if (t.startsWith('pt')) return /^pt-(pt|ao|mz|cv|gw|st|tl)/.test(t) ? 'pt-PT' : 'pt-BR'
  const base = t.split('-')[0] === 'in' ? 'id' : t.split('-')[0]
  return LANGS.includes(base) ? base : null
}
let saved = null
try {
  saved = match(localStorage.getItem('plaintext-lang') ?? '')
} catch {}
export const LANG = saved ?? (navigator.languages ?? [navigator.language]).map(match).find(Boolean) ?? 'en'
/** The locale dates are written in: the browser's own when it speaks LANG, else its default (lib/i18n.js LOCALE). */
function valid(tag) {
  try {
    return Intl.getCanonicalLocales(tag).length > 0
  } catch {
    return false
  }
}
export const LOCALE = (navigator.languages ?? [navigator.language]).find((l) => match(l) === LANG && valid(l)) ?? (saved ? LANG : undefined)
const dict = STRINGS[LANG]
document.documentElement.lang = LANG
document.documentElement.dir = LANG === 'ar' ? 'rtl' : 'ltr'

/** `s` in this language, its `{name}`s filled from `vars`; a var that is a DOM node makes it a list for append(). */
export function t(s, vars) {
  let v = (own(dict, s) && dict[s]) || s
  if (typeof v === 'object') v = v[new Intl.PluralRules(LANG).select(Number(vars?.n))] ?? v.other
  if (!vars) return v
  const parts = v.split(/\{(\w+)\}/)
  const fill = (p, i) => (i % 2 && own(vars, p) ? vars[p] : i % 2 ? `{${p}}` : p)
  if (!Object.values(vars).some((x) => x instanceof Node)) return parts.map((p, i) => String(fill(p, i))).join('')
  return parts.map(fill).filter((p) => p !== '')
}

if (LANG !== 'en') {
  document.title = t(document.title)
  for (const e of document.querySelectorAll('[data-i18n]')) {
    if (!e.childElementCount && e.textContent.trim()) e.textContent = t(e.textContent.trim().replace(/\s+/g, ' '))
    for (const a of ['aria-label', 'title', 'placeholder']) if (e.hasAttribute(a)) e.setAttribute(a, t(e.getAttribute(a)))
  }
}

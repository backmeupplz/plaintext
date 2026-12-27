import Foundation

// The language the app speaks (UI.md "Languages"): the one chosen in Settings → Language or in the system's
// settings for the app, else the system's, else English. The strings are Localizable.xcstrings, which
// tools/i18n.py writes from i18n/<lang>.json, keyed by the English text, so a string nobody has translated yet,
// or an error that carries a value, shows in English. SwiftUI looks up the literals it takes (Text, Button, Label…); everything
// else goes through t().

/// The language the app speaks, as the catalog names it (`de`, `pt-BR`, `zh-Hant`).
let appLanguage = Bundle.main.preferredLocalizations.first ?? "en"
private let appLocale = Locale(identifier: appLanguage)

/// `s` in the app's language, its `{name}`s filled from `vars`; `{n}` (an Int) also picks the plural form.
func t(_ s: String, _ vars: [String: Any] = [:]) -> String {
    var v = Bundle.main.localizedString(forKey: s, value: s, table: nil)
    // A string with {n} comes back as a plural format with %lld where {n} goes.
    if let n = vars["n"] as? Int, v.contains("%") { v = String(format: v, locale: appLocale, n) }
    // One pass, so a value with braces in it (a device named "{name}") stays as it is.
    var out = "", rest = v[...]
    while let r = rest.range(of: #"\{\w+\}"#, options: .regularExpression) {
        out += rest[..<r.lowerBound]
        out += vars[String(rest[r].dropFirst().dropLast())].map { "\($0)" } ?? String(rest[r])
        rest = rest[r.upperBound...]
    }
    return out + rest
}

/// `t` with a count: `t("{n} items", n: 3)`.
func t(_ s: String, n: Int, _ vars: [String: Any] = [:]) -> String { t(s, vars.merging(["n": n]) { a, _ in a }) }

/// Every language, in its own words, in the order Settings lists them.
let languages: [(code: String, name: String)] = [
    ("en", "English"), ("ar", "العربية"), ("de", "Deutsch"), ("es", "Español"), ("fr", "Français"), ("hi", "हिन्दी"),
    ("id", "Bahasa Indonesia"), ("it", "Italiano"), ("ja", "日本語"), ("ko", "한국어"), ("nl", "Nederlands"), ("pl", "Polski"),
    ("pt-BR", "Português (Brasil)"), ("pt-PT", "Português (Portugal)"), ("ru", "Русский"), ("sv", "Svenska"), ("th", "ไทย"),
    ("tr", "Türkçe"), ("uk", "Українська"), ("vi", "Tiếng Việt"), ("zh-Hans", "简体中文"), ("zh-Hant", "繁體中文"),
]

/// A vault's name as shown: the two the app makes, stored as "Personal" and "Account", in the app's language.
func vaultName(_ name: String) -> String { name == "Personal" || name == "Account" ? t(name) : name.isEmpty ? t("Unnamed vault") : name }

func accountLabel(_ a: AccountInfo?) -> String {
    guard let a else { return "" }
    return "\(a.username)@\(a.server.components(separatedBy: "://").last ?? a.server)"
}

/// A label inside a sentence ("Copy password"): lowercase, but not German (nouns are capitalized) or an
/// all-capitals word (PIN, URL), which lowercasing in Turkish would also misspell.
func lower(_ s: String) -> String {
    if appLanguage == "de" { return s }
    return s.split(separator: " ", omittingEmptySubsequences: false).map { w in
        w.count > 1 && w == w.uppercased(with: appLocale) ? String(w) : w.lowercased(with: appLocale)
    }.joined(separator: " ")
}

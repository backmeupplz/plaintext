#!/usr/bin/env python3
"""Plaintext's translations (UI.md "Languages").

i18n/<lang>.json is the translation memory every app shares: the English text as the key, the translation as the
value, or for a string with a count ({n}) an object of plural forms (CLDR categories: one, few, many, other…).
i18n/en.json holds only the English plural forms. i18n/GLOSSARY.md says how the product's words are translated.

    python3 tools/i18n.py keys      # every English string the apps use, one per line with where it is (JSON)
    python3 tools/i18n.py missing L # the strings language L lacks, with where they're used (JSON), to translate
    python3 tools/i18n.py gen       # write the files the apps load, from the memory
    python3 tools/i18n.py check     # CI: every language has every string, the same {placeholders}, its plural
                                    # forms, no strings nobody uses, and the generated files are up to date

Strings are found in the source: t('…') calls in the JS (web/, extension/, viewer/), literals marked /* i18n */
(in the extension's background, which can't load the catalogs and lets the page translate its messages by
lookup), the text and aria-label/title/placeholder of elements marked data-i18n in the HTML, the extension's
own messages (MESSAGES, for the manifest and the content script, through chrome.i18n), and from the Rust core
the item kinds and built-in field names and its complete static messages (the pages translate them by lookup).

The Apple apps' strings are t("…") calls in their Swift, and the literals SwiftUI looks up itself (Text("…"),
Button("…"), .navigationTitle("…")…, see SWIFTUI), and the History lines (CHANGES), plus the errors the core sends them, which errorText() translates
by lookup: the ffi's own sentences, and its refusals as it capitalizes them.

The Android app's strings are t("…") calls in its Kotlin (android/app/src/*/kotlin) and the History lines (CHANGES),
plus the core's errors as the Apple apps get them, which errorText() and problemText() translate by lookup the same way.

The Linux app's strings are t("…") and tf("…", …) calls in its Rust (linux/src), and literals marked /* i18n */ (kept
in tables, shown through t()), plus the core's errors as the Apple apps get them, which error_text() and the sync
problems translate by lookup.

Generated: extension/lib/i18n/<lang>.js (web app + extension pages), extension/_locales/<locale>/messages.json,
viewer/i18n.js (the share-link page, every language in one file), apple/Shared/Localizable.xcstrings and
apple/Plaintext/InfoPlist.xcstrings and apple/AutoFill/InfoPlist.xcstrings (the Apple apps' String Catalogs),
android/app/src/main/res/values*/i18n.xml (Android's string resources, one name per English text) and
android/app/src/main/kotlin/com/borodutch/plaintext/Strings.kt (the English text -> resource table t() looks in),
linux/src/i18n/<lang>.json (the Linux app's strings, which it embeds), windows/Core/i18n/<lang>.json (the Windows
app's, which it embeds), client/src/i18n/<lang>.json (the vault activity lines the core says in every app's language,
from the /* i18n */ literals in client/src/l10n.rs).

The Windows app's strings are L("…") and Lf("…", …) calls in its C# (windows/App, windows/Core), and literals marked
/* i18n */ (kept in tables, shown through Lookup()), plus the core's errors as the Apple apps get them, which
Text.Error() and Text.Problem() translate by lookup.
"""
import hashlib
import html.parser
import json
import pathlib
import re
import sys

root = pathlib.Path(__file__).resolve().parent.parent
mem = root / "i18n"

# The 21 languages besides English (ABS+'s), with the extension's _locales name for each.
LANGS = {"ar": "ar", "de": "de", "es": "es", "fr": "fr", "hi": "hi", "id": "id", "it": "it", "ja": "ja", "ko": "ko", "nl": "nl",
         "pl": "pl", "pt-BR": "pt_BR", "pt-PT": "pt_PT", "ru": "ru", "sv": "sv", "th": "th", "tr": "tr", "uk": "uk", "vi": "vi",
         "zh-Hans": "zh_CN", "zh-Hant": "zh_TW"}
# The plural categories each language must give (CLDR); `other` always. French, Spanish, Italian and Portuguese
# have `many` only for millions, which falls back to `other`.
PLURALS = {"ar": {"zero", "one", "two", "few", "many"}, "ru": {"one", "few", "many"}, "uk": {"one", "few", "many"},
           "pl": {"one", "few", "many"}, "ja": set(), "ko": set(), "th": set(), "vi": set(), "id": set(), "zh-Hans": set(),
           "zh-Hant": set(), "tr": {"one"}}
CATEGORIES = {"zero", "one", "two", "few", "many", "other"}
# Plural categories that stand for exactly one number, so their form may say it in words instead of {n}.
EXACT = {"ar": ("zero", "one", "two")}

# The extension's chrome.i18n messages (manifest, context menu, content script): name -> English. Its one {placeholder}
# ({keys}, {site}) becomes $1.
MESSAGES = {
    "description": "Password manager that fills and saves logins, post-quantum encrypted on your devices before servers see them.",
    "fill": "Fill the best login for this page",
    "open": "Open Plaintext",
    "signIn": "Sign in with Plaintext",
    "close": "Close",
    "openFromMenu": "Open Plaintext from the browser’s menu, under Extensions, to choose a login.",
    "openFromToolbar": "Click Plaintext in the toolbar to choose a login, or press {keys} to fill the best one.",
    "unlockAsk": "Sign in to {site} with Plaintext?",
    "unlockLocked": "Plaintext is locked.",
    "notNow": "Not now",
    "unlock": "Unlock",
    "unlockFromToolbar": "Click Plaintext in the toolbar to unlock it. This page signs in once it’s open.",
    "openApp": "Open the Plaintext app on this computer.",
    "fillCard": "Fill a card",
    "fillIdentity": "Fill an identity",
    "newPassword": "Generate a password",
    "cardAsk": "Fill {title}?",
    "openForCard": "Click Plaintext in the toolbar to continue.",
}
# Safari refuses a longer manifest description; Chrome's limit is 132.
DESCRIPTION_MAX = 112

JS = ["web", "extension", "extension/lib"]
VIEWER = ["viewer"]
RUST = ["wasm/src/extension.rs", "client/src/lib.rs", "core/src/lib.rs"]
# The History lines every app says in its language (client/src/changes.rs): its /* i18n */ literals.
CHANGES = "client/src/changes.rs"
# Why one of the items of a merge stayed where it was (`CHANGED`).
MERGE = "client/src/organize.rs"
# Refusals only a bug or another program would see, which stay English.
INTERNAL = {"bad JSON from the extension", "bad recipe", "not a team action", "request failed", "another call is still running"}

SWIFT = ["apple/Plaintext", "apple/Shared", "apple/AutoFill", "apple/Safari"]
SWIFT_SKIP = {"ShotDriver.swift"}  # a DEBUG-only screenshot driver
# The SwiftUI calls whose first string literal is a LocalizedStringKey, which SwiftUI looks up in the catalog itself.
SWIFTUI = re.compile(r"(?:(?<![\w.])(?:Text|Button|Label|Toggle|Section|TextField|SecureField|Picker|Menu|LabeledContent|Link|"
                     r"NavigationLink|ProgressView|ContentUnavailableView|CommandMenu|GroupBox|DisclosureGroup)|"
                     r"\.(?:navigationTitle|help|accessibilityLabel|accessibilityHint|accessibilityValue|alert|confirmationDialog|badge))"
                     r"\(\s*(\"(?:[^\"\\\n]|\\.)*\")")
SWIFT_T = re.compile(r"(?<![\w.])t\(\s*(\"(?:[^\"\\\n]|\\.)*\")")
# The usage strings iOS and macOS show when the app asks for a permission (Info.plist and the project's INFOPLIST_KEY_s).
PLIST_KEYS = ("NSCameraUsageDescription", "NSFaceIDUsageDescription", "NFCReaderUsageDescription", "NSLocalNetworkUsageDescription",
              "NSLocationWhenInUseUsageDescription", "NSLocationUsageDescription")

KOTLIN = ["android/app/src/main/kotlin/com/borodutch/plaintext", "android/app/src/play/kotlin/com/borodutch/plaintext",
          "android/app/src/foss/kotlin/com/borodutch/plaintext"]
KT_T = re.compile(r'(?<![\w.])t\(\s*("(?:[^"\\\n]|\\.)*")')
ANDROID_RES = "android/app/src/main/res"
# Android's resource folder for each language (Indonesian is still `in` to Android's resources).
ANDROID_DIRS = {"ar": "ar", "de": "de", "es": "es", "fr": "fr", "hi": "hi", "id": "in", "it": "it", "ja": "ja", "ko": "ko", "nl": "nl",
                "pl": "pl", "pt-BR": "pt-rBR", "pt-PT": "pt-rPT", "ru": "ru", "sv": "sv", "th": "th", "tr": "tr", "uk": "uk", "vi": "vi",
                "zh-Hans": "b+zh+Hans", "zh-Hant": "b+zh+Hant"}

LINUX = "linux/src"
# t("…") or tf("…", …), and /* i18n */ "…"; a Rust literal may go on over lines (a \ at a line's end).
RS_T = re.compile(r'(?<![\w.:])(?:(?:crate::)?l10n::)?tf?\(\s*(r#*)?("(?:[^"\\]|\\.)*")', re.S)
RS_MARKED = re.compile(r'/\*\s*i18n\s*\*/\s*(r#*)?("(?:[^"\\]|\\.)*")', re.S)
TEMPLATE = "core/src/template.rs"
# The activity lines the Rust core says in the apps' languages (client/src/l10n.rs): its /* i18n */ literals.
CLIENT = "client/src/l10n.rs"
CLIENT_OUT = "client/src/i18n"
WINDOWS = ["windows/App", "windows/Core"]
WINDOWS_OUT = "windows/Core/i18n"
# L("…") or Lf("…", …), and /* i18n */ "…". What comes before the quote ($ or @) and a + after it are refused, since the
# key must be the whole literal; so is L( or Lf( with no literal at all (other text goes through Lookup()).
CS_T = re.compile(r'(?<![\w.])Lf?\(\s*([$@]*)("(?:[^"\\\n]|\\.)*")(\s*\+)?')
CS_BARE = re.compile(r'(?<![\w.])Lf?\((?!\s*[$@]*")|(?:(?<![\w.])Lf?\(|/\*\s*i18n\s*\*/)\s*[$@]*"""')
CS_MARKED = re.compile(r'/\*\s*i18n\s*\*/\s*([$@]*)("(?:[^"\\\n]|\\.)*")(\s*\+)?')

STR = r"""'(?:[^'\\\n]|\\.)*'|"(?:[^"\\\n]|\\.)*"|`(?:[^`\\$]|\\.|\$(?!\{))*`"""
T_CALL = re.compile(r"(?<![\w$])(?:(?<=\.\.\.)|(?<!\.))t\(\s*(" + STR + r")")
MARKED = re.compile(r"/\*\s*i18n\s*\*/\s*(" + STR + r")")


def unquote(s):
    body = s[1:-1]
    return re.sub(r"\\(u\{[0-9a-fA-F]+\}|u[0-9a-fA-F]{4}|.)", lambda m: {"n": "\n", "t": "\t"}.get(m[1], chr(int(m[1][1:].strip("{}"), 16)) if m[1][0] == "u" and len(m[1]) > 1 else m[1]), body)


def js_files(dirs):
    for d in dirs:
        yield from (p for p in sorted((root / d).glob("*.js")) if p.name != "i18n.js")


class Html(html.parser.HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.found, self.stack = [], []

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if "data-i18n" in a:
            self.found += [(self.getpos()[0], a[k]) for k in ("aria-label", "title", "placeholder") if a.get(k)]
        for s in self.stack:
            s[2] = True  # has a child element
        if tag not in ("input", "meta", "link", "br", "img", "hr"):
            self.stack.append([tag, "data-i18n" in a, False, "", self.getpos()[0]])

    def handle_endtag(self, tag):
        while self.stack:
            t, marked, kids, text, line = self.stack.pop()
            if marked and not kids and text.strip():
                self.found.append((line, " ".join(text.split())))
            if t == tag:
                break

    def handle_data(self, data):
        if self.stack:
            self.stack[-1][3] += data


def html_keys(p):
    h = Html()
    h.feed(p.read_text(encoding="utf-8"))
    return h.found


def template_src():
    return (root / TEMPLATE).read_text(encoding="utf-8").split("#[cfg(test)]")[0]


def template_icons():
    """The pictures an item template can have (core/src/template.rs ICONS), which every app names by lookup."""
    icons = template_src().split("pub const ICONS")[1].split("];")[0]
    return [(TEMPLATE, m[1]) for m in re.finditer(r'\("[a-z]+", "([^"]+)"\)', icons)]


def template_refusals():
    """Why a template isn't kept: the client passes these on as they are (`Refused`)."""
    return re.findall(r'return Err\("([^"]+)"\)', template_src())


def rust_keys():
    out = []
    item = (root / "core/src/item.rs").read_text(encoding="utf-8")
    kinds = item[item.index("pub const KINDS"):]
    kinds = kinds[:kinds.index("\n];")]
    for m in re.finditer(r'\(\s*"([a-z_]+)",\s*"([^"]+)",\s*&\[', kinds):
        # The name, and the id the extension's popup shows as it is (`login`, `driver_license`).
        out += [("core/src/item.rs", m[2]), ("core/src/item.rs KINDS id, shown lowercase as an item's kind", m[1])]
    for m in re.finditer(r'\(\s*"([^"]*)",\s*"([^"]+)",\s*"[a-z_]+"\s*\)', kinds):
        out += [("core/src/item.rs", s) for s in (m[1], m[2]) if s]
    out += template_icons()
    out += [(TEMPLATE, s) for s in template_refusals()]
    out += [(MERGE, m) for m in re.findall(r'CHANGED: &str = "([^"]*)"', (root / MERGE).read_text(encoding="utf-8"))]
    for f in RUST:
        src = (root / f).read_text(encoding="utf-8").split("#[cfg(test)]")[0]
        for m in re.finditer(r'(?<![\w#])"((?:[^"\\]|\\.)*)"', src):
            s = m[1].replace('\\"', '"')
            if re.match(r"[A-Z][^{}\\]* [^{}\\]*[.!?]$", s) and "  " not in s:
                out.append((f, s))
        # The core's refusals and errors with no value in them, which the pages show (often lowercase, after a colon).
        for m in re.finditer(r'(?:Refused|js_sys::Error::new|named)\((?:\s*"[a-z_]+",)?\s*"((?:[^"\\]|\\.)*)"', src):
            s = m[1].replace('\\"', '"')
            if " " in s and "{" not in s and s not in INTERNAL:
                out.append((f, s))
    return out


def changes_keys():
    """The History lines the apps that show History say (client/src/changes.rs): its /* i18n */ literals. Another app
    takes them too once it shows History."""
    src = (root / CHANGES).read_text(encoding="utf-8").split("#[cfg(test)]")[0]
    return [(f"{CHANGES}:{src.count(chr(10), 0, m.start()) + 1}", rust_unquote(m[2])) for m in RS_MARKED.finditer(src)]


def swift_unquote(s):
    return re.sub(r"\\(u\{[0-9a-fA-F]+\}|.)", lambda m: {"n": "\n", "t": "\t", "0": "\0"}.get(m[1], chr(int(m[1][2:-1], 16)) if m[1][0] == "u" and len(m[1]) > 1 else m[1]), s[1:-1])


def swift_files():
    for d in SWIFT:
        yield from (p for p in sorted((root / d).glob("*.swift")) if p.name not in SWIFT_SKIP)


def swift_keys():
    """[(where, key)] in the Swift, and [(where, problem)] for strings the catalog can't hold."""
    out, bad = [], []
    for p in swift_files():
        src = p.read_text(encoding="utf-8")
        for rx in (SWIFT_T, SWIFTUI):
            for m in rx.finditer(src):
                where = f"{p.relative_to(root)}:{src.count(chr(10), 0, m.start()) + 1}"
                if "\\(" in m[1]:
                    bad.append((where, f"{m[1]} interpolates: write t(\"… {{name}} …\", [\"name\": x]) instead"))
                elif m[1] != '""':
                    out.append((where, swift_unquote(m[1])))
    return out, bad


def kotlin_files():
    for d in KOTLIN:
        yield from sorted((root / d).glob("*.kt"))


def kotlin_unquote(s):
    return re.sub(r"\\(u[0-9a-fA-F]{4}|.)", lambda m: {"n": "\n", "t": "\t", "r": "\r", "b": "\b"}.get(m[1], chr(int(m[1][1:], 16)) if m[1][0] == "u" and len(m[1]) > 1 else m[1]), s[1:-1])


def kotlin_keys():
    """[(where, key)] of the t("…") calls in the Android app's Kotlin, and [(where, problem)] for templates in them."""
    out, bad = [], []
    for p in kotlin_files():
        if p.name == "Strings.kt":
            continue
        src = p.read_text(encoding="utf-8")
        # t("…"), or /* i18n */ "…" for a text kept in English (as state, in a report) and shown through t() later.
        for m in [*KT_T.finditer(src), *MARKED.finditer(src)]:
            where = f"{p.relative_to(root)}:{src.count(chr(10), 0, m.start()) + 1}"
            if re.search(r"(?<!\\)\$[\w{]", m[1]):
                bad.append((where, f"{m[1]} is a template: write t(\"… {{name}} …\", \"name\" to x) instead"))
            elif m[1] != '""':
                out.append((where, kotlin_unquote(m[1])))
    return out, bad


def rust_unquote(s):
    return re.sub(r"\\(\n\s*|u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)", lambda m: "" if m[1][0] == "\n" else {"n": "\n", "t": "\t", "r": "\r", "0": "\0"}.get(m[1], chr(int(m[1][2:-1] if m[1][0] == "u" else m[1][1:], 16)) if m[1][0] in "ux" and len(m[1]) > 1 else m[1]), s[1:-1], flags=re.S)


def linux_keys():
    """[(where, key)] of the t("…")/tf("…") calls and /* i18n */ literals in the Linux app, and [(where, problem)]."""
    out, bad = [], []
    for p in sorted((root / LINUX).glob("*.rs")):
        src = p.read_text(encoding="utf-8").split("#[cfg(test)]")[0]
        for m in [*RS_T.finditer(src), *RS_MARKED.finditer(src)]:
            where = f"{p.relative_to(root)}:{src.count(chr(10), 0, m.start()) + 1}"
            if m[1]:
                bad.append((where, "a raw string: write a plain \"…\" literal"))
            elif m[2] != '""':
                out.append((where, rust_unquote(m[2])))
    return out, bad


def cs_unquote(s):
    return re.sub(r"\\(u[0-9a-fA-F]{4}|x[0-9a-fA-F]{1,4}|.)", lambda m: {"n": "\n", "t": "\t", "r": "\r", "0": "\0"}.get(m[1], chr(int(m[1][1:], 16)) if m[1][0] in "ux" and len(m[1]) > 1 else m[1]), s[1:-1])


def windows_keys():
    """[(where, key)] of the L("…")/Lf("…") calls and /* i18n */ literals in the Windows app, and [(where, problem)]."""
    out, bad = [], []
    for p in sorted(f for d in WINDOWS for f in (root / d).glob("*.cs")):
        if p.name == "L10n.cs":
            continue
        # Comments go (a <c>L("…")</c> in a doc comment), keeping the line count; "//" inside a literal is left alone.
        src = re.sub(r'^(\s*)//.*$', r"\1", p.read_text(encoding="utf-8"), flags=re.M)
        for m in [*CS_T.finditer(src), *CS_MARKED.finditer(src)]:
            where = f"{p.relative_to(root)}:{src.count(chr(10), 0, m.start()) + 1}"
            if m[1]:
                bad.append((where, f"{m[1]}{m[2]} isn't a plain literal: write Lf(\"… {{name}} …\", (\"name\", x)) instead"))
            elif m[3]:
                bad.append((where, f"{m[2]} + …: the key must be one whole literal"))
            elif m[2] != '""':
                out.append((where, cs_unquote(m[2])))
        for m in CS_BARE.finditer(src):
            bad.append((f"{p.relative_to(root)}:{src.count(chr(10), 0, m.start()) + 1}", "L()/Lf() take one plain \"…\" literal: use Lookup() for other text"))
    return out, bad


def sentence(s):
    """A refusal as the ffi shows it (PlaintextError::Invalid's capitalize())."""
    s = s[:1].upper() + s[1:]
    return s if s.endswith(".") else s + "."


# The core's errors the ffi passes on as PlaintextError::Invalid: not the ones it maps to a variant of its own.
CORE_INVALID = r'Error::(?!BadSecretKey|BadInvite|BadUsername|Tampered|Rollback|ManifestMismatch|ReadOnly)\w+ => f\.write_str\("((?:[^"\\]|\\.)*)"\)'


def apple_rust_keys():
    """The core's errors as the Apple apps get them, through the ffi's PlaintextError."""
    out = []
    ffi = (root / "ffi/src/lib.rs").read_text(encoding="utf-8").split("\n#[cfg(test)]")[0]
    shown = ffi[ffi.index("impl std::fmt::Display for PlaintextError"):]
    for m in re.finditer(r'f\.write_str\("((?:[^"\\]|\\.)*)"\)', shown[:shown.index("\n}\n")]):
        out.append(("ffi/src/lib.rs", m[1].replace('\\"', '"')))
    # Refusals and the core's own errors, which reach the app as PlaintextError::Invalid (capitalized, with a period).
    for f, rx in (("ffi/src/lib.rs", r'Invalid \{ message: "((?:[^"\\]|\\.)*)"'), ("client/src/lib.rs", r'Refused\("((?:[^"\\]|\\.)*)"'), (MERGE, r'CHANGED: &str = "([^"]*)"'),
                  ("core/src/lib.rs", CORE_INVALID), ("client/src/import.rs", r'(?<![\w.])err\("((?:[^"\\]|\\.)*)"\)')):
        src = (root / f).read_text(encoding="utf-8").split("\n#[cfg(test)]")[0]
        out += [(f, sentence(("couldn't import: " if f.endswith("import.rs") else "") + m[1].replace('\\"', '"'))) for m in re.finditer(rx, src) if "{" not in m[1]]
    out += template_icons() + [(TEMPLATE, sentence(s)) for s in template_refusals()]
    # Sync problems with no value in them, as problemText() shows them (capitalized, no period added).
    for f in ("ffi/src/lib.rs", "client/src/lib.rs"):
        src = (root / f).read_text(encoding="utf-8").split("\n#[cfg(test)]")[0]
        out += [(f, m[1][:1].upper() + m[1][1:]) for m in re.finditer(r'problems\.push\("((?:[^"\\]|\\.)*)"', src) if "{" not in m[1]]
    return out


def plist_strings(target="Plaintext"):
    """{key: English} of a target's permission strings (Plaintext or AutoFill): its Info.plist and its build settings."""
    out = {}
    pbx = (root / "apple/Plaintext.xcodeproj/project.pbxproj").read_text(encoding="utf-8")
    plist = (root / ("apple/Info.plist" if target == "Plaintext" else f"apple/{target}-Info.plist")).read_text(encoding="utf-8")
    # The target's build configurations: the XCBuildConfiguration blocks whose INFOPLIST_FILE is its plist.
    configs = [b for b in re.findall(r"buildSettings = \{(.*?)\n\t\t\t\};", pbx, re.S) if re.search(rf'INFOPLIST_FILE = "?{"Info" if target == "Plaintext" else target + "-Info"}\.plist', b)]
    for k in PLIST_KEYS:
        m = re.search(rf"<key>{k}</key>\s*<string>([^<]*)</string>", plist) or next(filter(None, (re.search(rf'INFOPLIST_KEY_{k} = "((?:[^"\\]|\\.)*)";', c) for c in configs)), None)
        if m:
            out[k] = m[1]
    return out


def keys():
    """{surface: {key: first place it's used}} for the surfaces whose files are generated."""
    js, viewer = {}, {}
    for dirs, into in ((JS, js), (VIEWER, viewer)):
        for p in js_files(dirs):
            src = p.read_text(encoding="utf-8")
            for rx in (T_CALL, MARKED):
                for m in rx.finditer(src):
                    into.setdefault(unquote(m[1]), f"{p.relative_to(root)}:{src.count(chr(10), 0, m.start()) + 1}")
        for d in dirs:
            for p in sorted((root / d).glob("*.html")):
                for line, s in html_keys(p):
                    into.setdefault(s, f"{p.relative_to(root)}:{line}")
    for f, s in [*rust_keys(), *changes_keys()]:
        js.setdefault(s, f)
        if f.endswith("item.rs"):  # the share-link page shows items' built-in field names too
            viewer.setdefault(s, f)
    viewer.setdefault("Shared item · Plaintext", "viewer/index.html")
    ext = {s: f"tools/i18n.py MESSAGES[{n}]" for n, s in MESSAGES.items()}
    apple = {}
    for where, s in [*swift_keys()[0], *changes_keys()]:
        apple.setdefault(s, where)
    for f, s in [*rust_keys(), *apple_rust_keys()]:
        apple.setdefault(s, f)
    for target in ("Plaintext", "AutoFill"):
        for k, s in plist_strings(target).items():
            apple.setdefault(s, f"apple {target} Info.plist {k}")
    android = {}
    for where, s in [*kotlin_keys()[0], *changes_keys()]:
        android.setdefault(s, where)
    for f, s in [*rust_keys(), *apple_rust_keys()]:
        android.setdefault(s, f)
    linux = {}
    for where, s in [*linux_keys()[0], *changes_keys()]:
        linux.setdefault(s, where)
    for f, s in [*rust_keys(), *apple_rust_keys()]:
        linux.setdefault(s, f)
    # The security-key errors the ffi gives the Linux app whole (not the ones it adds a value to).
    usb = (root / "ffi/src/usb_key.rs").read_text(encoding="utf-8").split("#[cfg(test)]")[0]
    for m in re.finditer(r'(?<!const ACCESS: &str = )"([A-Z][^"\\{]*[.!?])"', usb):
        linux.setdefault(m[1], "ffi/src/usb_key.rs")
    windows = {}
    for where, s in windows_keys()[0]:
        windows.setdefault(s, where)
    for f, s in [*rust_keys(), *apple_rust_keys()]:
        windows.setdefault(s, f)
    # Why a private key can't be used: Import key in every app, and the SSH agent in the desktop apps' Settings.
    # And what a handover from another app says of items that were already here, where the system has one.
    for f, into in (("client/src/ssh.rs", (js, apple, android, linux, windows)), ("client/src/import.rs", (apple, android))):
        for m in RS_MARKED.finditer((root / f).read_text(encoding="utf-8").split("#[cfg(test)]")[0]):
            for surface in into:
                surface.setdefault(rust_unquote(m[2]), f)
    # Why a PIN can't unlock, in the two that have one of their own.
    for m in RS_MARKED.finditer((root / "core/src/pin.rs").read_text(encoding="utf-8")):
        for surface in (js, linux):
            surface.setdefault(rust_unquote(m[2]), "core/src/pin.rs")
    src = (root / CLIENT).read_text(encoding="utf-8").split("#[cfg(test)]")[0]
    client = {rust_unquote(m[2]): f"{CLIENT}:{src.count(chr(10), 0, m.start()) + 1}" for m in RS_MARKED.finditer(src)}
    return {"js": js, "viewer": viewer, "ext": ext, "apple": apple, "android": android, "linux": linux, "windows": windows, "client": client}


def all_keys(k):
    out = {}
    for surface in k.values():
        for s, where in surface.items():
            out.setdefault(s, where)
    return out


def load(lang):
    p = mem / f"{lang}.json"
    return json.loads(p.read_text(encoding="utf-8")) if p.exists() else {}


def holes(s):
    return sorted(set(re.findall(r"\{(\w+)\}", s)))


def generated(k):
    """{path: content} of every generated file."""
    out = {}
    en = load("en")
    head = "// Written by tools/i18n.py from i18n/{lang}.json: edit that, then run `python3 tools/i18n.py gen`.\n"
    for lang in ["en", *LANGS]:
        d = load(lang)
        sub = {s: d[s] for s in k["js"] if s in d} if lang != "en" else {s: v for s, v in en.items() if s in k["js"]}
        out[f"extension/lib/i18n/{lang}.js"] = head.format(lang=lang) + "export default " + json.dumps(sub, ensure_ascii=False, indent=0, sort_keys=True) + "\n"
    for lang, loc in [("en", "en"), *LANGS.items()]:
        d = load(lang) if lang != "en" else {}
        msgs = {}
        for n, s in MESSAGES.items():
            v = d.get(s, s)
            msgs[n] = {"message": re.sub(r"\{\w+\}", "$1", v)}
        out[f"extension/_locales/{loc}/messages.json"] = json.dumps(msgs, ensure_ascii=False, indent=2) + "\n"
    viewer = {lang: {s: load(lang)[s] for s in k["viewer"] if s in load(lang)} for lang in LANGS}
    viewer["en"] = {s: v for s, v in load("en").items() if s in k["viewer"]}
    tpl = (root / "tools/i18n-viewer.js").read_text(encoding="utf-8")
    out["viewer/i18n.js"] = tpl.replace("/*STRINGS*/{}", json.dumps(viewer, ensure_ascii=False, sort_keys=True, separators=(",", ":")))
    out["apple/Shared/Localizable.xcstrings"] = catalog({s: s for s in k["apple"]})
    out["apple/Plaintext/InfoPlist.xcstrings"] = catalog(plist_strings())
    out["apple/AutoFill/InfoPlist.xcstrings"] = catalog(plist_strings("AutoFill"))
    out.update(android(k["android"]))
    for lang in ["en", *LANGS]:
        d = load(lang)
        sub = {s: d[s] for s in k["linux"] if s in d}
        out[f"{LINUX}/i18n/{lang}.json"] = json.dumps(sub, ensure_ascii=False, indent=0, sort_keys=True) + "\n"
        sub = {s: d[s] for s in k["windows"] if s in d}
        out[f"{WINDOWS_OUT}/{lang}.json"] = json.dumps(sub, ensure_ascii=False, indent=0, sort_keys=True) + "\n"
        sub = {s: d[s] for s in k["client"] if s in d}
        out[f"{CLIENT_OUT}/{lang}.json"] = json.dumps(sub, ensure_ascii=False, indent=0, sort_keys=True) + "\n"
    return out


def res_name(s):
    return "t_" + hashlib.sha1(s.encode("utf-8")).hexdigest()[:12]


def res_escape(v):
    """A string resource's text: XML, then Android's own escapes, and spaces it would otherwise collapse or trim."""
    v = v.replace("\\", "\\\\").replace("'", "\\'").replace('"', '\\"').replace("\n", "\\n").replace("\t", "\\t")
    v = v.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")
    v = re.sub(r"(?<= ) |^ | $", r"\\u0020", v)
    return "\\" + v if v[:1] in ("@", "?") else v


def android(keys):
    """{path: content}: Android's string resources for every language, and Strings.kt, which maps the English to them."""
    out, names = {}, {}
    for s in sorted(keys):
        n = res_name(s)
        assert names.setdefault(n, s) == s, f"two strings share the resource name {n}"
    plural = {s for s in keys if "{n}" in s}
    head = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!-- Written by tools/i18n.py from i18n/{lang}.json: edit that, then run `python3 tools/i18n.py gen`. -->\n<resources>\n"
    for lang, folder in [("en", ""), *((l, "-" + d) for l, d in ANDROID_DIRS.items())]:
        d = load(lang)
        lines = [f'    <string name="i18n_language">{lang}</string>']
        for s in sorted(keys):
            v = d.get(s, s)
            if s in plural:
                forms = v if isinstance(v, dict) else {"other": v}
                items = "".join(f'\n        <item quantity="{c}">{res_escape(f)}</item>' for c, f in sorted(forms.items()))
                lines.append(f'    <plurals name="{res_name(s)}">{items}\n    </plurals>')
            else:
                fmt = ' formatted="false"' if "%" in v else ""
                lines.append(f'    <string name="{res_name(s)}"{fmt}>{res_escape(v)}</string>')
        out[f"{ANDROID_RES}/values{folder}/i18n.xml"] = head.format(lang=lang) + "\n".join(lines) + "\n</resources>\n"

    def kq(s):
        return '"' + s.replace("\\", "\\\\").replace('"', '\\"').replace("$", "\\$").replace("\n", "\\n").replace("\t", "\\t").replace("\r", "\\r") + '"'
    kt = ["// Written by tools/i18n.py from the t(\"…\") calls: run `python3 tools/i18n.py gen` after changing one.",
          "package com.borodutch.plaintext", "",
          "/** The English text -> its string resource (i18n.xml), for t(). */",
          "internal val STRINGS: Map<String, Int> = hashMapOf(",
          *(f"    {kq(s)} to R.string.{res_name(s)}," for s in sorted(keys) if s not in plural), ")", "",
          "/** The English text with {n} -> its plural resource. */",
          "internal val PLURALS: Map<String, Int> = hashMapOf(",
          *(f"    {kq(s)} to R.plurals.{res_name(s)}," for s in sorted(plural)), ")", ""]
    out["android/app/src/main/kotlin/com/borodutch/plaintext/Strings.kt"] = "\n".join(kt)
    return out


def catalog(entries):
    """A String Catalog of {key: English}, every language from the memory. A string with {n} gets its plural forms
    as a format with %lld for {n}, which t() fills (apple/Shared/L10n.swift); other {name}s stay for t() too."""
    def unit(v):
        return {"stringUnit": {"state": "translated", "value": v}}

    def forms(v):
        return {"variations": {"plural": {c: unit(f.replace("%", "%%").replace("{n}", "%lld")) for c, f in sorted(v.items())}}}

    langs = {lang: load(lang) for lang in ["en", *LANGS]}
    strings = {}
    for key, s in sorted(entries.items()):
        loc = {}
        for lang, d in langs.items():
            # English needs its own entry for plural forms, and in the Info.plist catalogs, whose keys aren't the text.
            v = d.get(s) if lang != "en" or "{n}" in s else (s if key != s else None)
            if isinstance(v, dict):
                loc[lang] = forms(v)
            elif isinstance(v, str):
                loc[lang] = unit(v)
        strings[key] = {"extractionState": "manual", "localizations": loc} if loc else {"extractionState": "manual"}
    return json.dumps({"sourceLanguage": "en", "strings": strings, "version": "1.0"}, ensure_ascii=False, indent=2, sort_keys=True) + "\n"


def gen(k):
    for path, content in generated(k).items():
        p = root / path
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(content, encoding="utf-8")
    keep = {f"{lang}.js" for lang in ["en", *LANGS]}
    for p in (root / "extension/lib/i18n").glob("*.js"):
        if p.name not in keep:
            p.unlink()


def check(k):
    errors = []
    every = all_keys(k)
    en = load("en")
    for s in every:
        if "{n}" in s and s not in en:
            errors.append(f"i18n/en.json lacks the English plural forms of {s!r} ({every[s]})")
    for s, v in en.items():
        if s not in every:
            errors.append(f"i18n/en.json: {s!r} is used nowhere")
        elif not isinstance(v, dict) or "other" not in v or "one" not in v:
            errors.append(f"i18n/en.json: {s!r} needs `one` and `other`")
        elif any(holes(f) != holes(s) for f in v.values()):
            errors.append(f"i18n/en.json: {s!r} has a form whose placeholders differ from the key's")
    for lang in LANGS:
        d = load(lang)
        if not d:
            errors.append(f"i18n/{lang}.json is missing")
            continue
        for s, where in every.items():
            if s not in d:
                errors.append(f"{lang}: no translation of {s!r} ({where})")
                continue
            v = d[s]
            forms = list(v.items()) if isinstance(v, dict) else [(None, v)]
            if "{n}" in s:
                if not isinstance(v, dict):
                    errors.append(f"{lang}: {s!r} needs plural forms")
                    continue
                need = PLURALS.get(lang, {"one"}) | {"other"}
                if not need <= v.keys() or not v.keys() <= CATEGORIES:
                    errors.append(f"{lang}: {s!r} has plural forms {sorted(v)}, needs {sorted(need)}")
            elif isinstance(v, dict):
                errors.append(f"{lang}: {s!r} has plural forms but no {{n}}")
                continue
            for cat, f in forms:
                if not isinstance(f, str) or not f.strip():
                    errors.append(f"{lang}: {s!r} is empty")
                # Only a form for an exact number (Arabic's zero, one, two) may leave out {n}; nothing may drop another.
                elif holes(f) != holes(s) and not (set(holes(s)) - set(holes(f)) == {"n"} and set(holes(f)) <= set(holes(s)) and cat in EXACT.get(lang, ())):
                    errors.append(f"{lang}: {s!r} has placeholders {holes(f)}, the English {holes(s)}")
        for s in d:
            if s not in every:
                errors.append(f"{lang}: {s!r} is used nowhere")
        desc = d.get(MESSAGES["description"], "")
        if len(desc) > DESCRIPTION_MAX:
            errors.append(f"{lang}: the extension's description is {len(desc)} characters, over {DESCRIPTION_MAX}")
    errors += [f"{where}: {problem}" for where, problem in swift_keys()[1]]
    errors += [f"{where}: {problem}" for where, problem in kotlin_keys()[1]]
    errors += [f"{where}: {problem}" for where, problem in linux_keys()[1]]
    errors += [f"{where}: {problem}" for where, problem in windows_keys()[1]]
    made = generated(k)
    for path, content in made.items():
        p = root / path
        if not p.exists() or p.read_text(encoding="utf-8") != content:
            errors.append(f"{path} is out of date: run python3 tools/i18n.py gen")
    for p in [*(root / "extension/lib/i18n").glob("*"), *(root / "extension/_locales").glob("*/*"), *(root / ANDROID_RES).glob("values*/i18n.xml"), *(root / LINUX / "i18n").glob("*"), *(root / WINDOWS_OUT).glob("*"), *(root / CLIENT_OUT).glob("*")]:
        if p.relative_to(root).as_posix() not in made:
            errors.append(f"{p.relative_to(root)} isn't one tools/i18n.py writes: remove it")
    for e in errors:
        print(e, file=sys.stderr)
    if errors:
        sys.exit(f"{len(errors)} translation problems")
    print(f"{len(every)} strings in {len(LANGS)} languages")


if __name__ == "__main__":
    cmd = sys.argv[1] if len(sys.argv) > 1 else "check"
    k = keys()
    if cmd == "keys":
        print(json.dumps(all_keys(k), ensure_ascii=False, indent=1))
    elif cmd == "missing":
        d, every = load(sys.argv[2]), all_keys(k)
        print(json.dumps({s: w for s, w in every.items() if s not in d}, ensure_ascii=False, indent=1))
    elif cmd == "gen":
        gen(k)
    elif cmd == "check":
        check(k)
    else:
        sys.exit(__doc__)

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

Generated: extension/lib/i18n/<lang>.js (web app + extension pages), extension/_locales/<locale>/messages.json,
viewer/i18n.js (the share-link page, every language in one file).
"""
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

# The extension's chrome.i18n messages (manifest, context menu, content script): name -> English. {keys} becomes $1.
MESSAGES = {
    "description": "Fills and saves logins from Plaintext vaults, post-quantum encrypted on your devices before servers see them.",
    "fill": "Fill the best login for this page",
    "open": "Open Plaintext",
    "signIn": "Sign in with Plaintext",
    "close": "Close",
    "openFromMenu": "Open Plaintext from the browser’s menu, under Extensions, to choose a login.",
    "openFromToolbar": "Click Plaintext in the toolbar to choose a login, or press {keys} to fill the best one.",
}
# Safari refuses a longer manifest description; Chrome's limit is 132.
DESCRIPTION_MAX = 112

JS = ["web", "extension", "extension/lib"]
VIEWER = ["viewer"]
RUST = ["wasm/src/extension.rs", "client/src/lib.rs", "core/src/lib.rs"]
# Refusals only a bug or another program would see, which stay English.
INTERNAL = {"bad JSON from the extension", "bad recipe", "not a team action", "request failed", "another call is still running"}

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
    for f, s in rust_keys():
        js.setdefault(s, f)
        if f.endswith("item.rs"):  # the share-link page shows items' built-in field names too
            viewer.setdefault(s, f)
    viewer.setdefault("Shared item · Plaintext", "viewer/index.html")
    ext = {s: f"tools/i18n.py MESSAGES[{n}]" for n, s in MESSAGES.items()}
    return {"js": js, "viewer": viewer, "ext": ext}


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
            msgs[n] = {"message": v.replace("{keys}", "$1")}
        out[f"extension/_locales/{loc}/messages.json"] = json.dumps(msgs, ensure_ascii=False, indent=2) + "\n"
    viewer = {lang: {s: load(lang)[s] for s in k["viewer"] if s in load(lang)} for lang in LANGS}
    viewer["en"] = {s: v for s, v in load("en").items() if s in k["viewer"]}
    tpl = (root / "tools/i18n-viewer.js").read_text(encoding="utf-8")
    out["viewer/i18n.js"] = tpl.replace("/*STRINGS*/{}", json.dumps(viewer, ensure_ascii=False, sort_keys=True, separators=(",", ":")))
    return out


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
    made = generated(k)
    for path, content in made.items():
        p = root / path
        if not p.exists() or p.read_text(encoding="utf-8") != content:
            errors.append(f"{path} is out of date: run python3 tools/i18n.py gen")
    for p in [*(root / "extension/lib/i18n").glob("*"), *(root / "extension/_locales").glob("*/*")]:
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

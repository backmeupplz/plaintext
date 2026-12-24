#!/usr/bin/env python3
"""getplaintext.org in every language (#1668): the English pages are the source, and this writes docs/<lang>/ from them.

i18n/site/<lang>.json (named as i18n/<lang>.json is) is the site's translation memory: the English text of each segment as the key, its translation
as the value. A segment is a run of text with its inline markup (a paragraph, a list item, a heading, a table cell),
and its tags are numbered placeholders (`<a1>…</a1>`, `<code1>…</code1>`, `<nw1>` for a no-wrap span, `<wbr1/>`), so
a link can change its address without changing the text to translate. Attribute text (title, alt, aria-label, meta
descriptions, the landing page's data-* labels) and the JSON-LD names are keys too, as plain text.

    python3 tools/site.py keys       # every key, with the page it's on (JSON)
    python3 tools/site.py missing L  # the keys language L lacks (JSON)
    python3 tools/site.py merge L F  # check the translations in JSON file F and add them to L's memory
    python3 tools/site.py gen        # write docs/<lang>/, the language links on the English pages and the sitemap
                                     # (with the day each page last changed, from git: run it before you commit,
                                     # after an edit to privacy or terms too)
    python3 tools/site.py check      # CI: every language has every key, each keeps its placeholders, code and
                                     # numbers, and the generated pages are up to date

Not translated: privacy and terms (English, with the French ones at /fr/privacy/ and /fr/terms/, approvals
2026-11-24), the 404 page (Pages serves one for every address) and /subscribed/ (Stripe's fixed return address),
nor code, commands, the field's phrases (data-say) in scripts its ASCII glyphs can't draw.
"""
import html
import json
import pathlib
import re
import subprocess
import sys
from datetime import date, datetime, timezone

root = pathlib.Path(__file__).resolve().parent.parent
docs = root / "docs"
mem = root / "i18n" / "site"
ORIGIN = "https://getplaintext.org"
BLOG = "https://blog.getplaintext.org"  # in every language too, at BLOG/<folder>/

# (folder, BCP 47 tag, name in the language itself, og:locale), ABS+'s 21 languages, as absplus.app names them.
LANGS = [("ar", "ar", "العربية", "ar_AR"), ("de", "de", "Deutsch", "de_DE"), ("es", "es", "Español", "es_ES"),
         ("fr", "fr", "Français", "fr_FR"), ("hi", "hi", "हिन्दी", "hi_IN"), ("id", "id", "Bahasa Indonesia", "id_ID"),
         ("it", "it", "Italiano", "it_IT"), ("ja", "ja", "日本語", "ja_JP"), ("ko", "ko", "한국어", "ko_KR"),
         ("nl", "nl", "Nederlands", "nl_NL"), ("pl", "pl", "Polski", "pl_PL"), ("pt-br", "pt-BR", "Português (Brasil)", "pt_BR"),
         ("pt-pt", "pt-PT", "Português (Portugal)", "pt_PT"), ("ru", "ru", "Русский", "ru_RU"), ("sv", "sv", "Svenska", "sv_SE"),
         ("th", "th", "ไทย", "th_TH"), ("tr", "tr", "Türkçe", "tr_TR"), ("uk", "uk", "Українська", "uk_UA"),
         ("vi", "vi", "Tiếng Việt", "vi_VN"), ("zh-hans", "zh-Hans", "简体中文", "zh_CN"), ("zh-hant", "zh-Hant", "繁體中文", "zh_TW")]
TAG = {f: c for f, c, *_ in LANGS}
RTL = {"ar"}
# field.js draws its phrases with ASCII glyphs, so these keep the English ones.
NOT_LATIN = {"ar", "hi", "ja", "ko", "ru", "th", "uk", "zh-hans", "zh-hant"}
# Pages that stay English, with the French ones as their only alternate (hreflang as in their <head>).
LEGAL = ["/terms/", "/privacy/"]

VOID = {"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"}
INLINE = {"a", "abbr", "b", "bdi", "br", "cite", "code", "em", "i", "kbd", "mark", "q", "s", "samp", "small", "span",
          "strong", "sub", "sup", "time", "u", "var", "wbr"}
SKIP = {"script", "style", "svg", "pre", "template", "textarea"}
ATTRS = {"title", "alt", "aria-label", "placeholder", "data-label", "data-sub", "data-on", "data-off", "data-plain",
         "data-say", "data-copied", "data-copy-label", "data-copied-label"}
META = {"description", "og:title", "og:description", "og:image:alt", "twitter:title", "twitter:description", "twitter:image:alt"}
EXTRA = ["Language"]  # keys the generator itself uses: the language links' label

TOKEN = re.compile(r"<!--.*?-->|<![^>]*>|</([a-zA-Z][\w-]*)\s*>"
                   r"|<([a-zA-Z][\w-]*)((?:\s+[^\s=>/]+(?:\s*=\s*(?:\"[^\"]*\"|'[^']*'|[^\s>\"']+))?)*)\s*(/?)>", re.S)
ATTR = re.compile(r"([^\s=>/]+)(?:\s*=\s*(?:\"([^\"]*)\"|'([^']*)'|([^\s>\"']+)))?")
PLACE = re.compile(r"<(/?)([a-z]+)(\d+)(/?)>")
BLOCK = re.compile(r"(<!-- (hreflang|locales|languages) -->)(.*?)(<!-- /\2 -->)", re.S)


class El:
    def __init__(self, tag, start, end, attrs):
        self.tag, self.start, self.end, self.attrs = tag, start, end, attrs  # attrs: [(name, value, vstart, vend)]
        self.kids, self.close = [], None  # close: (start, end) of the end tag

    def get(self, name):
        return next((v for n, v, *_ in self.attrs if n == name), None)

    @property
    def stop(self):
        return self.close[1] if self.close else self.end


class Text:
    def __init__(self, start, end):
        self.start, self.stop = start, end


def parse(src):
    """The page as a tree of El and Text, every node with its place in the source. Our pages close every element."""
    top = El("#root", 0, 0, [])
    stack, pos = [top], 0
    while pos < len(src):
        m = TOKEN.search(src, pos)
        if not m:
            stack[-1].kids.append(Text(pos, len(src)))
            break
        if m.start() > pos:
            stack[-1].kids.append(Text(pos, m.start()))
        pos = m.end()
        if m.group(0).startswith("<!"):
            continue
        if m.group(1):
            tag = m.group(1).lower()
            if stack[-1].tag != tag:
                line = src.count("\n", 0, m.start()) + 1
                raise SystemExit(f"line {line}: </{tag}> closes <{stack[-1].tag}>")
            stack.pop().close = (m.start(), m.end())
            continue
        tag, off = m.group(2).lower(), m.start(3)
        attrs = []
        for a in ATTR.finditer(m.group(3)):
            g = 2 if a.group(2) is not None else 3 if a.group(3) is not None else 4
            vs, ve = (off + a.start(g), off + a.end(g)) if a.group(g) is not None else (None, None)
            attrs.append((a.group(1).lower(), a.group(g), vs, ve))
        el = El(tag, m.start(), m.end(), attrs)
        stack[-1].kids.append(el)
        if tag in ("script", "style"):
            close = re.compile(rf"</{tag}\s*>", re.I).search(src, pos)
            el.kids.append(Text(pos, close.start()))
            el.close, pos = (close.start(), close.end()), close.end()
        elif tag not in VOID and not m.group(4):
            stack.append(el)
    if len(stack) > 1:
        raise SystemExit(f"<{stack[-1].tag}> is never closed")
    return top


def skipped(el):
    return el.tag in SKIP or el.get("translate") == "no"


def inline(node):
    return isinstance(node, Text) or (node.tag in INLINE and not skipped(node) and all(map(inline, node.kids)))


def name(el):
    return "nw" if el.tag == "span" and el.get("class") == "nw" else el.tag


class Page:
    def __init__(self, path):
        self.path = path  # relative to docs/
        raw = (docs / path).read_text()
        self.src = BLOCK.sub(lambda m: m.group(1) + m.group(4), raw)  # the managed blocks, emptied
        self.url = "/" + path[: -len("index.html")]
        self.tree = parse(self.src)
        self.segments = []  # (start, stop, key, {placeholder: El}, code: {placeholder: inner key})
        self.walk(self.tree)

    def walk(self, el):
        run = []
        for kid in el.kids + [None]:
            if kid is not None and inline(kid):
                run.append(kid)
                continue
            self.flush(run)
            run = []
            if isinstance(kid, El) and not skipped(kid):
                self.walk(kid)

    def flush(self, run):
        src = self.src
        while True:
            while run and isinstance(run[0], Text) and not src[run[0].start:run[0].stop].strip():
                run = run[1:]
            while run and isinstance(run[-1], Text) and not src[run[-1].start:run[-1].stop].strip():
                run = run[:-1]
            if len(run) == 1 and isinstance(run[0], El) and run[0].tag != "code":
                run = run[0].kids  # a link or a bold run holding all the text: its tag isn't part of the text
                continue
            break
        if not any(self.words(n) for n in run):
            return
        first, last = run[0], run[-1]
        start = first.start + (len(src[first.start:first.stop]) - len(src[first.start:first.stop].lstrip()) if isinstance(first, Text) else 0)
        stop = last.stop - (len(src[last.start:last.stop]) - len(src[last.start:last.stop].rstrip()) if isinstance(last, Text) else 0)
        places, code, count = {}, {}, {}
        key = re.sub(r"\s+", " ", "".join(self.key(n, places, code, count, start, stop) for n in run))
        self.segments.append((start, stop, key, places, code))

    def words(self, node):
        """Whether a node has text to translate: any outside <code>."""
        if isinstance(node, Text):
            return bool(re.search(r"[^\W\d_]", html.unescape(self.src[node.start:node.stop])))
        return node.tag != "code" and any(self.words(k) for k in node.kids)

    def key(self, node, places, code, count, start, stop):
        if isinstance(node, Text):
            return self.src[max(node.start, start):min(node.stop, stop)]
        n = name(node)
        count[n] = count.get(n, 0) + 1
        p = f"{n}{count[n]}"
        places[p] = node
        if node.tag in VOID:
            return f"<{p}/>"
        inner = "".join(self.key(k, places, code, count, start, stop) for k in node.kids)
        if node.tag == "code":
            code[p] = re.sub(r"\s+", " ", inner)
        return f"<{p}>{inner}</{p}>"

    def attr_keys(self, lang):
        """The attribute and JSON-LD keys, with where they sit: [(vstart, vend, key)], [(script El, data)]."""
        out, ld = [], []

        def visit(el):
            if el.tag == "script" and el.get("type") == "application/ld+json":
                ld.append(el)
                return
            if el.tag in SKIP or el.tag == "#text":
                return
            for n, v, vs, ve in el.attrs:
                if v is None:
                    continue
                if (n in ATTRS and (el.get("translate") != "no" or n in ("title", "alt", "aria-label")) and not (n == "data-say" and lang in NOT_LATIN)) \
                        or (n == "content" and el.tag == "meta" and (el.get("name") or el.get("property")) in META):
                    out.append((vs, ve, html.unescape(v)))  # the key is the text, so an entity is no number
            for k in el.kids:
                if isinstance(k, El):
                    visit(k)
        visit(self.tree)
        return out, ld

    def keys(self, lang=None):
        attrs, ld = self.attr_keys(lang)
        out = [s[2] for s in self.segments] + [a[2] for a in attrs]
        for el in ld:
            out += ld_keys(json.loads(self.src[el.kids[0].start:el.kids[0].stop]))
        return out


def ld_text(data, k, v):
    """Whether JSON-LD data[k] is text to translate: descriptions, headlines, breadcrumb and offer names (not the
    product's own name)."""
    return isinstance(v, str) and (k in ("description", "headline") or (k == "name" and data.get("@type") in ("ListItem", "Offer") and v != "Plaintext"))


def ld_keys(data):
    out = []
    if isinstance(data, dict):
        for k, v in data.items():
            if ld_text(data, k, v):
                out.append(v)
            else:
                out += ld_keys(v)
    elif isinstance(data, list):
        for v in data:
            out += ld_keys(v)
    return out


def ld_localize(data, t, d):
    if isinstance(data, dict):
        out = {}
        for k, v in data.items():
            if ld_text(data, k, v):
                out[k] = t(v)
            elif k in ("url", "item") and isinstance(v, str) and v.startswith(ORIGIN + "/"):
                out[k] = ORIGIN + href(v[len(ORIGIN):], d)
            else:
                out[k] = ld_localize(v, t, d)
        return out
    if isinstance(data, list):
        return [ld_localize(v, t, d) for v in data]
    return data


def pages():
    return ["index.html", "docs/index.html"] + sorted(str(p.relative_to(docs)) for p in (docs / "docs").glob("*/index.html"))


def href(h, d):
    """A link on a page in language d: the home page and the docs have a copy in d, French also privacy and terms."""
    if d == "en":
        return h
    if h.rstrip("/") == BLOG:
        return f"{BLOG}/{d}/"
    if h == "/" or h.startswith(("/#", "/docs/", "/?")):
        return f"/{d}{h}"
    if d == "fr" and h.startswith(("/privacy/", "/terms/")):
        return "/fr" + h
    return h


def load(d):
    p = mem / f"{TAG[d]}.json"
    return json.loads(p.read_text()) if p.exists() else {}


def all_keys():
    seen = {}
    for path in pages():
        for k in Page(path).keys():
            seen.setdefault(k, path)
    for k in EXTRA:
        seen.setdefault(k, "(language links)")
    return seen


def needed(d):
    """The keys language d needs: all of them, less the field's phrases in scripts it can't draw."""
    seen = {}
    for path in pages():
        for k in Page(path).keys(d):
            seen.setdefault(k, path)
    for k in EXTRA:
        seen.setdefault(k, "(language links)")
    return seen


def problems(key, value):
    """What a translation breaks: its placeholders, the code in it, a number from the English, or the markup."""
    out = []
    if not isinstance(value, str) or not value.strip():
        return ["empty"]
    keyp = PLACE.findall(key)
    if not keyp:  # plain text (an attribute, a title, JSON-LD)
        if re.search(r"[<>\"]|&#?\w+;", value):
            out.append("plain text must not have < > \" or entities")
    else:
        want = {f"{t}{n}" for _, t, n, _ in keyp}
        voids = {f"{t}{n}" for _, t, n, v in keyp if v}
        droppable = lambda p: re.match(r"(nw|wbr|br)\d", p)

        def parents(s):
            """Each placeholder's enclosing one (a dropped <nw> doesn't count), and the nesting problems."""
            up, stack, bad = {}, [], []
            for close, t, n, void in PLACE.findall(s):
                p = f"{t}{n}"
                if bool(void) != (p in voids):
                    bad.append(f"<{p}> must be written as {'<' + p + '/>' if p in voids else '<' + p + '>…</' + p + '>'}")
                    continue
                if close:
                    if not stack or stack.pop() != p:
                        bad.append(f"</{p}> doesn't close the last open tag")
                    continue
                up.setdefault(p, []).append(next((q for q in reversed(stack) if not droppable(q)), None))
                if not void:
                    stack.append(p)
            if stack:
                bad.append(f"<{stack[-1]}> is never closed")
            return up, bad
        mine, bad = parents(value)
        out += bad
        got = [p for p, ups in mine.items() for _ in ups]
        extra = set(got) - want
        if extra or len(got) != len(set(got)):
            out.append(f"unknown or repeated placeholders: {sorted(extra) or got}")
        lost = {p for p in want - set(got) if not droppable(p)}
        if lost:
            out.append(f"missing placeholders: {sorted(lost)}")
        theirs = parents(key)[0]
        for p in set(got) & want:
            if not droppable(p) and mine[p] != theirs[p]:
                out.append(f"<{p}> must stay inside <{theirs[p][0]}>" if theirs[p][0] else f"<{p}> must not move inside <{mine[p][0]}>")
        for p in want & set(got):
            if p.startswith("code"):
                a = re.search(rf"<{p}>(.*?)</{p}>", key).group(1)
                b = re.search(rf"<{p}>(.*?)</{p}>", value)
                if b and re.sub(r"\s+", " ", b.group(1)) != a:
                    out.append(f"<{p}> must stay exactly {a!r}")
        if re.search(r"<(?![a-z]+\d+/?>|/[a-z]+\d+>)", value):
            out.append("a < that isn't a placeholder")
    nums = lambda s: re.findall(r"\d+", html.unescape(re.sub(r"<[^>]*>", "", s)))
    have = nums(value)
    for n in nums(key):
        if n in have:
            have.remove(n)
        else:
            out.append(f"the number {n} is missing (keep Western digits)")
    return out


def translate(page, d, t):
    """Page in language d (en: only its language links), with t(key) giving the text."""
    src = page.src
    rtl = d in RTL
    tag = next(c for f, c, *_ in LANGS if f == d) if d != "en" else "en"
    url = (f"/{d}" if d != "en" else "") + page.url
    edits = []  # (start, stop, text)
    if d != "en":
        attrs, ld = page.attr_keys(d)
        values = {(vs, ve): html.escape(t(v)) for vs, ve, v in attrs if t(v) != v}

        def start_tag(el):
            """El's start tag in language d: translated attributes, localized links, the page's language."""
            s, base, parts = src[el.start:el.end], el.start, []
            for n, v, vs, ve in el.attrs:
                if v is None:
                    continue
                new = values.get((vs, ve))
                if n == "href":
                    new = ORIGIN + href(v[len(ORIGIN):], d) if el.tag == "link" and el.get("rel") == "canonical" else href(v, d)
                elif el.tag == "meta" and el.get("property") == "og:url" and n == "content":
                    new = ORIGIN + url
                elif el.tag == "meta" and el.get("property") == "og:locale" and n == "content":
                    new = next(o for f, _, _, o in LANGS if f == d)
                elif el.tag == "html" and n == "lang":
                    new = tag + ('" dir="rtl' if rtl else "")
                if new is not None and new != v:
                    parts.append((vs - base, ve - base, new))
            for a, b, new in sorted(parts, reverse=True):
                s = s[:a] + new + s[b:]
            return s

        def flip(s):
            return s.translate(str.maketrans("→←", "←→")).replace("&rarr;", "\0").replace("&larr;", "&rarr;").replace("\0", "&larr;") if rtl else s

        covered = []
        for start, stop, key, places, _ in page.segments:
            value = flip(t(key))

            def back(m):
                el = places[m.group(2) + m.group(3)]
                return f"</{el.tag}>" if m.group(1) else start_tag(el)
            edits.append((start, stop, PLACE.sub(back, value)))
            covered.append((start, stop))

        def visit(el):
            if el.tag != "#root" and not any(a <= el.start < b for a, b in covered):
                new = start_tag(el)
                if new != src[el.start:el.end]:
                    edits.append((el.start, el.end, new))
            for k in el.kids:
                if isinstance(k, El):
                    visit(k)
        visit(page.tree)
        for el in ld:
            body = el.kids[0]
            data = ld_localize(json.loads(src[body.start:body.stop]), t, d)
            if isinstance(data, dict):
                data["inLanguage"] = tag
            edits.append((body.start, body.stop, "\n" + json.dumps(data, ensure_ascii=False).replace("</", "<\\/") + "\n"))
    out = src
    for a, b, new in sorted(edits, reverse=True):
        out = out[:a] + new + out[b:]

    def block(m):
        if m.group(2) == "hreflang":
            inner = "".join(f'\n<link rel="alternate" hreflang="{c}" href="{u}">' for c, u in alternates(page.url)) + "\n"
        elif m.group(2) == "locales":
            own = "en_US" if d == "en" else next(o for f, *_, o in LANGS if f == d)
            inner = "".join(f'\n<meta property="og:locale:alternate" content="{o}">' for o in ["en_US"] + [o for *_, o in LANGS] if o != own) + "\n"
        else:
            label = html.escape(t("Language")) if d != "en" else "Language"
            items = [("en", "", "English", "en")] + [(f, f"/{f}", n, c) for f, c, n, _ in LANGS]
            inner = f'<nav class="langs" aria-label="{label}">' + " ".join(
                f'<a href="{p}{page.url}" hreflang="{c}" lang="{c}"' + (' aria-current="page"' if f == d else "") + f">{n}</a>"
                for f, p, n, c in items) + "</nav>"
        return m.group(1) + inner + m.group(4)
    return BLOCK.sub(block, out)


def alternates(url):
    """A translated page's hreflang alternates, (tag, address): in its <head> and in the sitemap."""
    return [("en", ORIGIN + url)] + [(c, f"{ORIGIN}/{f}{url}") for f, c, *_ in LANGS] + [("x-default", ORIGIN + url)]


def changed():
    """The day (UTC) each page, by address, last changed: today if it isn't committed as it is, else its last commit's,
    or "unknown" when a shallow clone doesn't reach that commit."""
    def git(*args):
        return subprocess.run(["git", "-C", str(root), *args], check=True, capture_output=True, text=True).stdout
    shallow, days = git("rev-parse", "--is-shallow-repository").strip() == "true", {}
    for commit in git("log", "--format=%x00%ct %P", "--name-only", "--no-renames", "--", "docs").split("\0")[1:]:
        head, *paths = commit.split("\n")
        at, *parents = head.split()
        # A shallow clone's oldest commit seems to add every file, so its date says nothing about them.
        day = "unknown" if shallow and not parents else datetime.fromtimestamp(int(at), timezone.utc).date().isoformat()
        for path in filter(None, paths):
            days.setdefault(path, day)
    today = datetime.now(timezone.utc).date().isoformat()
    for path in (git("diff", "--name-only", "--no-renames", "HEAD", "--", "docs")
                 + git("ls-files", "--others", "--exclude-standard", "--", "docs")).splitlines():
        days[path] = today
    return {f"{ORIGIN}/{p[len('docs/'): -len('index.html')]}": day for p, day in days.items() if p.endswith("/index.html")}


def sitemap(days):
    """The sitemap, each page with the day it last changed (days: address to ISO date)."""
    urls = []  # (address, its alternates)
    for path in pages():
        alt = alternates("/" + path[: -len("index.html")])
        urls += [(u, alt) for c, u in alt[:-1]]
    for u in LEGAL:
        alt = [("en", ORIGIN + u), ("fr", f"{ORIGIN}/fr{u}")]
        urls += [(u, alt) for c, u in alt]
    return ('<?xml version="1.0" encoding="UTF-8"?>\n'
            '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:xhtml="http://www.w3.org/1999/xhtml">\n'
            + "".join(f"  <url><loc>{u}</loc>\n    <lastmod>{days.get(u)}</lastmod>" + "".join(f'\n    <xhtml:link rel="alternate" hreflang="{c}" href="{a}"/>' for c, a in alt)
                      + "\n  </url>\n" for u, alt in urls) + "</urlset>\n")


def outputs():
    """Every generated page and its content."""
    files = {}
    memo = {f: load(f) for f, *_ in LANGS}
    for path in pages():
        page = Page(path)
        files[path] = translate(page, "en", lambda k: k)
        for f, *_ in LANGS:
            files[f"{f}/{path}"] = translate(page, f, lambda k, m=memo[f]: m.get(k, k))
    return files


def save(d, data):
    (mem / f"{TAG[d]}.json").write_text(json.dumps(data, indent=1, sort_keys=True, ensure_ascii=False) + "\n")


def main():
    cmd = sys.argv[1] if len(sys.argv) > 1 else ""
    folders = [f for f, *_ in LANGS]
    if cmd == "keys":
        print(json.dumps(all_keys(), indent=1, ensure_ascii=False))
    elif cmd == "missing":
        d = sys.argv[2].lower()
        have = load(d)
        print(json.dumps({k: p for k, p in needed(d).items() if k not in have}, indent=1, ensure_ascii=False))
    elif cmd == "merge":
        d, data = sys.argv[2].lower(), json.loads(pathlib.Path(sys.argv[3]).read_text())
        want, bad = needed(d), 0
        for k, v in data.items():
            if k not in want:
                print(f"not a key: {k[:80]!r}", file=sys.stderr)
                bad += 1
            for p in problems(k, v):
                print(f"{k[:80]!r}: {p}", file=sys.stderr)
                bad += 1
        if bad:
            sys.exit(f"{bad} problems, nothing merged")
        mem.mkdir(parents=True, exist_ok=True)
        save(d, {**load(d), **data})
        print(f"merged {len(data)} into {d}")
    elif cmd == "gen":
        if "<lastmod>unknown<" in sitemap(changed()):  # before anything is written
            sys.exit("the sitemap needs each page's last change: run git fetch --unshallow, then gen again")
        for path, text in outputs().items():
            p = docs / path
            p.parent.mkdir(parents=True, exist_ok=True)
            if not p.exists() or p.read_text() != text:
                p.write_text(text)
        (docs / "sitemap.xml").write_text(sitemap(changed()))  # last, so the pages just written count as changed today
    elif cmd == "check":
        bad = []
        for d in folders:
            have, want = load(d), needed(d)
            bad += [f"{d}: missing {k[:70]!r} ({p})" for k, p in want.items() if k not in have]
            bad += [f"{d}: unused {k[:70]!r}" for k in have if k not in all_keys_cache()]
            bad += [f"{d}: {k[:70]!r}: {p}" for k, v in have.items() if k in want for p in problems(k, v)]
        for path in pages():
            src = (docs / path).read_text()
            bad += [f"docs/{path} has no <!-- {b} --> block" for b in ("hreflang", "locales", "languages") if f"<!-- {b} -->" not in src]
            page = Page(path)
            for el in page.attr_keys(None)[1]:
                data = json.loads(page.src[el.kids[0].start:el.kids[0].stop])
                if not isinstance(data, dict) or data.get("inLanguage") != "en":
                    bad.append(f'docs/{path}: its JSON-LD needs "inLanguage": "en"')
        made = outputs()
        kept = {"fr/privacy/index.html", "fr/terms/index.html"}  # by hand, checked by tools/legal-fr.py
        bad += [f"docs/{p.relative_to(docs)} isn't generated any more: delete it" for d in folders
                for p in (docs / d).rglob("*.html") if str(p.relative_to(docs)) not in made.keys() | kept]
        for path, text in made.items():
            p = docs / path
            if not p.exists() or p.read_text() != text:
                bad.append(f"docs/{path} is out of date: run python3 tools/site.py gen")
            if path.endswith(".html"):
                try:
                    parse(text)
                except SystemExit as e:
                    bad.append(f"docs/{path} doesn't parse: {e}")
        # Its dates are gen's, from git history: CI's checkout has none, and a squash merge can move them a day.
        have = (docs / "sitemap.xml").read_text()
        today = datetime.now(timezone.utc).date()
        days = {u: d for u, d in re.findall(r"<loc>(.*?)</loc>\n    <lastmod>(\d{4}-\d\d-\d\d)</lastmod>", have) if date.fromisoformat(d) <= today}
        if len(days) != have.count("<url>") or have != sitemap(days):
            bad.append("docs/sitemap.xml is out of date: run python3 tools/site.py gen")
        for line in bad[:200]:
            print(line)
        if bad:
            sys.exit(f"{len(bad)} problems")
    else:
        sys.exit(__doc__)


_all = None


def all_keys_cache():
    global _all
    _all = _all or all_keys()
    return _all


if __name__ == "__main__":
    main()

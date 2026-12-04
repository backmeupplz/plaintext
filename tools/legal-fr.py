#!/usr/bin/env python3
"""Check that the French terms and privacy policy (docs/fr/) still match the
English ones in shape: the same anchors, paragraphs, list items, links, code,
numbers and "last updated" date. It can't judge the wording, but a change to
the English text that isn't carried over to the French one almost always trips
one of these.

    python3 tools/legal-fr.py
"""
import re
import sys
from html import unescape
from html.parser import HTMLParser
from pathlib import Path

DOCS = Path(__file__).resolve().parent.parent / "docs"
MONTHS = "January February March April May June July August September October November December".split()
MOIS = "janvier février mars avril mai juin juillet août septembre octobre novembre décembre".split()


class Article(HTMLParser):
    def __init__(self):
        super().__init__()
        self.depth = 0  # > 0 inside <article>
        self.tags, self.ids, self.hrefs, self.code, self.text = [], [], [], [], []
        self.in_code = False

    def handle_starttag(self, tag, attrs):
        if tag == "article":
            self.depth += 1
        if not self.depth:
            return
        a = dict(attrs)
        if tag != "em":  # the French text puts the apps' English labels in <em>
            self.tags.append(tag)
        if tag in ("p", "li", "h2"):
            self.text.append("\n")  # numbers are compared block by block
        if "id" in a:
            self.ids.append(a["id"])
        if tag == "a":
            self.hrefs.append(a.get("href"))
        self.in_code = tag == "code"

    def handle_endtag(self, tag):
        if tag == "article":
            self.depth -= 1
        if tag == "code":
            self.in_code = False

    def handle_data(self, data):
        if self.depth:
            self.text.append(data.replace("\n", " "))  # only block starts split the text
            if self.in_code:
                self.code.append(data)


def parse(path):
    p = Article()
    html = path.read_text(encoding="utf-8")
    p.feed(html)
    p.description = unescape(re.search(r'<meta name="description" content="([^"]*)"', html)[1])
    p.say = unescape(re.search(r'data-say="([^"]*)"', html)[1])  # the phrases drifting in the background
    return p


def numbers(text):
    # Per block, in order; 3,49 and 3.49 are the same number.
    return [[m.replace(",", ".") for m in re.findall(r"\d+(?:[.,]\d+)?", block)] for block in text.split("\n")]


def date(text, months):
    m = re.search(r"(\d+)(?:er)?\s(\w+) (\d{4})" if months is MOIS else r"(\w+) (\d+), (\d{4})", text)
    if not m:
        return None
    day, month, year = (m[1], m[2], m[3]) if months is MOIS else (m[2], m[1], m[3])
    return (int(year), months.index(month) + 1, int(day)) if month in months else None


def compare(name):
    en, fr = parse(DOCS / name / "index.html"), parse(DOCS / "fr" / name / "index.html")
    en_text, fr_text = " ".join(en.text).replace("\xa0", " "), " ".join(fr.text).replace("\xa0", " ")
    to_fr = lambda h: re.sub(r"^/(terms|privacy)/", r"/fr/\1/", h or "")
    checks = {
        "anchors": (en.ids, fr.ids),
        "elements": (en.tags, fr.tags),
        "links": ([to_fr(h) for h in en.hrefs], fr.hrefs),
        "code": (en.code, fr.code),
        "numbers": (numbers(en_text), numbers(fr_text)),
        "description numbers": (numbers(en.description), numbers(fr.description)),
        "data-say numbers": (numbers(en.say), numbers(fr.say)),
        "last updated": (date(en_text, MONTHS), date(fr_text, MOIS)),
    }
    bad = [k for k, (a, b) in checks.items() if a != b or a is None]
    for k in bad:
        print(f"{name}: {k} differ\n  en: {checks[k][0]}\n  fr: {checks[k][1]}")
    return not bad


ok = all([compare("terms"), compare("privacy")])
print("French legal pages match the English ones" if ok else "Update docs/fr/ to match the English pages")
sys.exit(0 if ok else 1)

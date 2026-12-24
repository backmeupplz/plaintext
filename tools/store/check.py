#!/usr/bin/env python3
"""Checks the store listings in every language of i18n/ (CI runs it):

    python3 tools/store/check.py [LANGUAGE...]

Each language needs its App Store listing (appstore/<locale>/listing.md), its Google Play texts
(fastlane/metadata/android/<language>/), its browser-store description (extension/store/listing/<language>.txt) and its
Microsoft Store listing (windows/store/listing/<language>.md) and screenshots (windows/store/shots/<language>/), its
browser-store screenshots' headlines (extension/store/headlines.json) and screenshots
(extension/store/shots/<language>/, extension/store/shots.mjs), every field within its store's limit, and every URL and
number of the English text (prices, key sizes, days), and its screenshots (tools/store/shots.py): every set listings.py
sends, each with its screens at its store's sizes.
es-MX (App Store) and es-419 (Play) are copies of the Spanish, for Latin America."""
import glob, json, os, re, struct, sys

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..")
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from listings import sections

# i18n/ code -> (App Store locale, Google Play language); the browser-store files use the i18n/ code
STORES = {"ar": ("ar-SA", "ar"), "de": ("de-DE", "de-DE"), "es": ("es-ES", "es-ES"), "fr": ("fr-FR", "fr-FR"), "hi": ("hi", "hi-IN"),
          "id": ("id", "id"), "it": ("it", "it-IT"), "ja": ("ja", "ja-JP"), "ko": ("ko", "ko-KR"), "nl": ("nl-NL", "nl-NL"),
          "pl": ("pl", "pl-PL"), "pt-BR": ("pt-BR", "pt-BR"), "pt-PT": ("pt-PT", "pt-PT"), "ru": ("ru", "ru-RU"), "sv": ("sv", "sv-SE"),
          "th": ("th", "th"), "tr": ("tr", "tr-TR"), "uk": ("uk", "uk"), "vi": ("vi", "vi"), "zh-Hans": ("zh-Hans", "zh-CN"),
          "zh-Hant": ("zh-Hant", "zh-TW")}
COPIES = {"appstore/es-MX/listing.md": "appstore/es-ES/listing.md",
          **{f"fastlane/metadata/android/es-419/{f}": f"fastlane/metadata/android/es-ES/{f}"
             for f in ("title.txt", "short_description.txt", "full_description.txt")}}
APPSTORE = {"Name": 30, "Subtitle": 30, "Keywords": 100, "Description": 4000}
OPTIONAL = {"Promotional text": 170}
PLAY = {"title.txt": 30, "short_description.txt": 80, "full_description.txt": 4000}
BROWSER = (250, 10000)  # Edge's limits, the narrowest of the browser stores
# windows/store/listing/<language>.md (Partner Center): a field's limit; Features and Search terms are one per line,
# at most 20 features and 7 search terms of 21 words in all. The short description takes 1000, but only 270 show.
WINDOWS = {"Short description": 270, "Description": 10000, "Features": 200, "Search terms": 30}
WINDOWS_LINES = {"Features": 20, "Search terms": 7}
# appstore/screenshots/<locale>/<folder>: each screen's size, in order (listings.DISPLAYS); a Duo's are 3 of its cover
# display, then 2 of the inner one; a Mac's at 1x or 2x
SHOTS = {"": [{(1320, 2868)}] * 3, "ipad-13": [{(2064, 2752)}] * 3, "duo": [{(1398, 2034)}] * 3 + [{(2853, 2007)}] * 2,
         "mac": [{(1440, 900), (2880, 1800)}] * 3}
PLAY_SHOTS = {"phoneScreenshots": (1080, 1920), "sevenInchScreenshots": (1920, 1080), "tenInchScreenshots": (2560, 1440)}
BROWSER_SHOTS = ["1-popup.png", "2-fill.png", "3-settings.png", "4-generator.png", "5-save.png"]  # each 1280×800
HEADLINES = json.load(open(os.path.join(ROOT, "extension/store/headlines.json"), encoding="utf-8"))


def size(path):
    """A PNG's or JPEG's width and height"""
    b = open(path, "rb").read()
    if b[:8] == b"\x89PNG\r\n\x1a\n":
        return struct.unpack(">II", b[16:24])
    i = 2
    while i + 9 < len(b):  # the JPEG's start-of-frame segment
        marker, length = b[i + 1], struct.unpack(">H", b[i + 2:i + 4])[0]
        if 0xC0 <= marker <= 0xCF and marker not in (0xC4, 0xC8, 0xCC):
            h, w = struct.unpack(">HH", b[i + 5:i + 9])
            return w, h
        i += 2 + length
    return None


def check_shots(folder, sizes, errors):
    files = sorted(glob.glob(os.path.join(ROOT, folder, "*.*")), key=lambda f: (len(f), f))  # 1.png … 10.png
    if len(files) != len(sizes):
        errors.append(f"{folder}: {len(files)} screenshots, not {len(sizes)}")
    if len({open(f, "rb").read() for f in files}) < len(files):  # a screen taken before the next one showed
        errors.append(f"{folder}: the same screenshot twice")
    for f, want in zip(files, sizes):
        if size(f) not in want:
            errors.append(f"{folder}/{os.path.basename(f)}: {size(f)}, not {' or '.join(map(str, sorted(want)))}")


def same_files(a, b):
    files = lambda d: {os.path.relpath(f, d): open(f, "rb").read() for f in glob.glob(os.path.join(d, "**", "*.*"), recursive=True)}
    return files(os.path.join(ROOT, a)) == files(os.path.join(ROOT, b))


def read(path):
    return open(os.path.join(ROOT, path), encoding="utf-8").read().strip()


def tokens(text):
    """URLs, and numbers with their separators dropped ($3.49 and 3,49 $ are both 349)"""
    urls = re.findall(r"https?://[^\s<>()]+[^\s<>().,]", text)
    rest = re.sub(r"https?://\S+", " ", text)
    return urls + [re.sub(r"[.,\u00a0\u202f]", "", n) for n in re.findall(r"\d+(?:[.,\u00a0\u202f]\d+)*", rest)]


def missing(english, text):
    have = tokens(text)
    out = []
    for t in tokens(english):
        if t in have:
            have.remove(t)
        else:
            out.append(t)
    return out


def check_keywords(path, texts, errors):
    """The App Store searches the name and subtitle too and joins words itself: a keyword that repeats one, or a phrase, wastes room"""
    said = set(re.split(r"[\s:：,，]+", f"{texts.get('Name', '')} {texts.get('Subtitle', '')}".lower()))
    words = texts.get("Keywords", "").lower().split(",")
    for w in sorted(set(words)):
        if not w or re.search(r"\s", w) or w in said or words.count(w) > 1:
            errors.append(f"{path}: keyword \"{w}\" is a phrase, padded, said twice, or in the name or subtitle")


def check(language, errors):
    asc, play = STORES[language]
    english = sections(os.path.join(ROOT, "appstore/listing.md"))
    files = {f"appstore/{asc}/listing.md": None, f"extension/store/listing/{language}.txt": None,
             **{f"fastlane/metadata/android/{play}/{f}": None for f in PLAY}}
    for path in files:
        if not os.path.isfile(os.path.join(ROOT, path)):
            errors.append(f"{path}: missing")
    if errors and any(e.startswith(tuple(files)) for e in errors):
        return
    texts = sections(os.path.join(ROOT, f"appstore/{asc}/listing.md"))
    for name, limit in APPSTORE.items():
        value = texts.get(name, "")
        if not value:
            errors.append(f"appstore/{asc}/listing.md: no {name}")
        elif len(value) > limit:
            errors.append(f"appstore/{asc}/listing.md: {name} is {len(value)} characters, over {limit}")
    for name, limit in OPTIONAL.items():
        if len(texts.get(name, "")) > limit:
            errors.append(f"appstore/{asc}/listing.md: {name} is {len(texts[name])} characters, over {limit}")
    check_keywords(f"appstore/{asc}/listing.md", texts, errors)
    if set(texts) != set(english):
        errors.append(f"appstore/{asc}/listing.md: sections {sorted(texts)}, not {sorted(english)}")
    lost = missing(english["Description"], texts.get("Description", ""))
    if lost:
        errors.append(f"appstore/{asc}/listing.md: the Description lost {lost}")
    for f, limit in PLAY.items():
        value = read(f"fastlane/metadata/android/{play}/{f}")
        if len(value) > limit:
            errors.append(f"fastlane/metadata/android/{play}/{f}: {len(value)} characters, over {limit}")
        lost = missing(read(f"fastlane/metadata/android/en-US/{f}"), value)
        if lost and f != "title.txt":
            errors.append(f"fastlane/metadata/android/{play}/{f}: lost {lost}")
    for folder, sizes in SHOTS.items():
        check_shots(os.path.join(f"appstore/screenshots/{asc}", folder), sizes, errors)
    for folder, wh in PLAY_SHOTS.items():
        check_shots(f"fastlane/metadata/android/{play}/images/{folder}", [{wh}] * 4, errors)
    value = read(f"extension/store/listing/{language}.txt")
    if not BROWSER[0] <= len(value) <= BROWSER[1]:
        errors.append(f"extension/store/listing/{language}.txt: {len(value)} characters, not {BROWSER[0]}–{BROWSER[1]}")
    lost = missing(read("extension/store/listing/en.txt"), value)
    if lost:
        errors.append(f"extension/store/listing/{language}.txt: lost {lost}")
    check_browser_shots(language, errors)


def check_browser_shots(language, errors):
    pairs = HEADLINES.get(language)
    if not (isinstance(pairs, list) and len(pairs) == len(HEADLINES["en"])
            and all(isinstance(p, list) and len(p) == 2 and all(isinstance(t, str) and t.strip() for t in p) for p in pairs)):
        errors.append(f"extension/store/headlines.json: {language} needs {len(HEADLINES['en'])} [headline, line] pairs")
    elif language != "en" and pairs == HEADLINES["en"]:
        errors.append(f"extension/store/headlines.json: {language} is the English, not translated")
    folder = f"extension/store/shots/{language}"
    names = sorted(os.path.basename(f) for f in glob.glob(os.path.join(ROOT, folder, "*.*")))
    if names != BROWSER_SHOTS:
        errors.append(f"{folder}: {names}, not {BROWSER_SHOTS}")
    check_shots(folder, [{(1280, 800)}] * len(BROWSER_SHOTS), errors)


def check_windows(language, errors):
    path = f"windows/store/listing/{language}.md"
    if not os.path.isfile(os.path.join(ROOT, path)):
        return errors.append(f"{path}: missing")
    english, texts = sections(os.path.join(ROOT, "windows/store/listing/en.md")), sections(os.path.join(ROOT, path))
    if list(texts) != list(english):
        errors.append(f"{path}: sections {list(texts)}, not {list(english)}")
    split = lambda name, text: text.splitlines() if name in WINDOWS_LINES else [text]
    for name, limit in WINDOWS.items():
        lines, want = split(name, texts.get(name, "")), len(split(name, english[name]))
        if len(lines) != want or len(lines) > WINDOWS_LINES.get(name, 1):
            errors.append(f"{path}: {name} has {len(lines)} lines; the English has {want}, and Partner Center takes {WINDOWS_LINES.get(name, 1)} at most")
        for line in lines:
            if len(line) > limit:
                errors.append(f"{path}: {name} \"{line[:40]}\" is {len(line)} characters, over {limit}")
            if not line or (name in WINDOWS_LINES and (line != line.strip() or line[0] in "-*•")):
                errors.append(f"{path}: {name} line \"{line[:40]}\" is empty, padded or bulleted")
            if re.search(r"https?://|getplaintext\.org", line):
                errors.append(f"{path}: a URL in {name} (Partner Center asks for none)")
    lost = missing(english["Description"], texts.get("Description", ""))
    if lost and language != "en":
        errors.append(f"{path}: the Description lost {lost}")
    terms = texts.get("Search terms", "").split()
    if len(terms) > 21:
        errors.append(f"{path}: Search terms have {len(terms)} words, over 21")


def check_windows_package(languages, errors):
    """The MSIX declares en-us and every listing's language, every language has its screenshots, and they fit Partner Center"""
    xml = read("windows/App/AppxManifest.xml")
    declared = {c.lower() for c in re.findall(r'<Resource Language="([^"]+)"', xml)}
    if declared != {"en-us", *(c.lower() for c in languages)}:
        errors.append(f"windows/App/AppxManifest.xml: declares {sorted(declared)}, not en-us and {sorted(languages)}")
    shots = glob.glob(os.path.join(ROOT, "windows/store/*.png"))
    if not 1 <= len(shots) <= 9:
        errors.append(f"windows/store: {len(shots)} screenshots, not 1–9")
    english = sorted(os.path.basename(f) for f in shots)
    for language in languages:  # each language's own set: windows/store/shots/<language>/, the English's names
        folder = f"windows/store/shots/{language}"
        names = sorted(os.path.basename(f) for f in glob.glob(os.path.join(ROOT, folder, "*.*")))
        if names != english:
            errors.append(f"{folder}: {names}, not {english}")
        shots += [os.path.join(ROOT, folder, n) for n in names]
        same = lambda n: open(os.path.join(ROOT, folder, n), "rb").read() == open(os.path.join(ROOT, "windows/store", n), "rb").read()
        if any(same(n) for n in set(names) & set(english)):
            errors.append(f"{folder}: a screenshot is the English one")
    for f in shots:
        w, h = size(f) or (0, 0)  # not a PNG or JPEG
        if min(w, h) < 768 or max(w, h) < 1366:
            errors.append(f"{os.path.relpath(f, ROOT)}: {w}×{h}, under 1366×768")


def check_english(errors):
    check_windows("en", errors)
    texts = sections(os.path.join(ROOT, "appstore/listing.md"))
    for name, limit in {**APPSTORE, **OPTIONAL}.items():
        if len(texts.get(name, "")) > limit:
            errors.append(f"appstore/listing.md: {name} is over {limit} characters")
    check_keywords("appstore/listing.md", texts, errors)
    for f, limit in PLAY.items():
        if len(read(f"fastlane/metadata/android/en-US/{f}")) > limit:
            errors.append(f"fastlane/metadata/android/en-US/{f}: over {limit} characters")
    if not BROWSER[0] <= len(read("extension/store/listing/en.txt")) <= BROWSER[1]:
        errors.append(f"extension/store/listing/en.txt: not {BROWSER[0]}–{BROWSER[1]} characters")
    check_browser_shots("en", errors)


def main():
    languages = sys.argv[1:] or sorted(os.path.basename(p)[:-5] for p in glob.glob(os.path.join(ROOT, "i18n/*.json")) if not p.endswith("/en.json"))
    errors = []
    unknown = set(languages) - set(STORES)
    if unknown:
        sys.exit(f"No stores for {sorted(unknown)}: add them to STORES in tools/store/check.py")
    for language in languages:
        check(language, errors)
        check_windows(language, errors)
    if not sys.argv[1:]:
        check_english(errors)
        check_windows_package(languages, errors)
        for copy, source in COPIES.items():
            if not os.path.isfile(os.path.join(ROOT, copy)) or read(copy) != read(source):
                errors.append(f"{copy}: not the same as {source}")
        # Release notes (Play and F-Droid take 500 characters), named after the release's versionCode
        for notes in glob.glob(os.path.join(ROOT, "fastlane/metadata/android/*/changelogs/*.txt")):
            if len(read(notes)) > 500:
                errors.append(f"{os.path.relpath(notes, ROOT)}: over Play's and F-Droid's 500 characters")
        for copy, source in (("appstore/screenshots/es-MX", "appstore/screenshots/es-ES"),
                             ("fastlane/metadata/android/es-419/images", "fastlane/metadata/android/es-ES/images")):
            if not same_files(copy, source):
                errors.append(f"{copy}: not the same screenshots as {source}")
    print("\n".join(errors) or f"Store listings: {len(languages)} languages OK")
    sys.exit(1 if errors else 0)


if __name__ == "__main__":
    main()

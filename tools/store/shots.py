#!/usr/bin/env python3
"""Files the screenshots the store-shot scripts take in other languages where listings.py sends them from:

    python3 tools/store/shots.py ios <dir> [ipad-13|duo]   from STORE=1 STORE_LANGS="…" apple/autofill.sh <simulator> <dir>
    python3 tools/store/shots.py mac <dir>                 from SHOT_LANGS="…" apple/mac-store-shots.sh <dir>
    python3 tools/store/shots.py play <dir>                from android/store-shots.py <emulator> <dir> LANG…

iOS: the test's <lang>-store-{items,item,watchtower} attachments (manifest.json), then a Duo's <lang>-inner-N, become
appstore/screenshots/<locale>/[<folder>/]1.png, 2.png…; Mac: <dir>/<lang>/*.jpg become …/<locale>/mac/1.jpg…;
Play: <dir>/{phone,seven,ten}/<lang>/N.png become fastlane/metadata/android/<language>/images/<kind>Screenshots/N.png.
Each language's old files in that folder go first. The Spanish also goes to es-MX and es-419, as its texts do."""
import glob, json, os, re, shutil, sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from check import ROOT, STORES

SCREENS = ("items", "item", "watchtower")


PLAY = {"phone": "phoneScreenshots", "seven": "sevenInchScreenshots", "ten": "tenInchScreenshots"}


def place(lang, folder, files, play=False):
    locales = [STORES[lang][play]] + ([("es-MX", "es-419")[play]] if lang == "es" else [])
    for locale in locales:
        dest = os.path.join(ROOT, "fastlane/metadata/android", locale, "images", folder) if play else \
            os.path.join(ROOT, "appstore/screenshots", locale, folder)
        os.makedirs(dest, exist_ok=True)
        for old in glob.glob(os.path.join(dest, "*.*")):
            os.remove(old)
        for i, f in enumerate(files, 1):
            shutil.copyfile(f, os.path.join(dest, f"{i}{os.path.splitext(f)[1]}"))
        print(f"{os.path.relpath(dest, ROOT)}: {len(files)}")


def ios(src, folder):
    shots = {}
    for test in json.load(open(os.path.join(src, "manifest.json"))):
        for a in test["attachments"]:
            m = re.match(r"\d+-(.+)-store-(items|item|watchtower)_", a["suggestedHumanReadableName"])
            if m:
                shots[m[1], m[2]] = os.path.join(src, a["exportedFileName"])
    langs([os.path.join(l, "") for l, _ in shots])
    for lang in sorted({l for l, _ in shots}):
        files = [shots[lang, s] for s in SCREENS if (lang, s) in shots]
        if len(files) < len(SCREENS):
            sys.exit(f"{lang}: only {len(files)} of the {len(SCREENS)} screens")
        inner = sorted(glob.glob(os.path.join(src, f"{lang}-inner-*.png")), key=lambda f: int(re.findall(r"\d+", f)[-1]))
        if folder == "duo" and len(inner) != 2:
            sys.exit(f"{lang}: {len(inner)} inner-display shots, not 2")
        place(lang, folder, files + inner)


def langs(dirs):
    """The language folders, each one a language of check.STORES, before anything is filed"""
    names = [os.path.basename(os.path.dirname(d)) for d in dirs]
    unknown = sorted(set(names) - set(STORES))
    if unknown:
        sys.exit(f"Not a language of tools/store/check.py: {unknown}")
    return dirs


def mac(src):
    for d in langs(sorted(glob.glob(os.path.join(src, "*", "")))):
        lang, files = os.path.basename(os.path.dirname(d)), sorted(glob.glob(os.path.join(d, "*.jpg")))
        if len(files) != 3:  # the items, the shared vault, Watchtower
            sys.exit(f"{lang}: {len(files)} Mac screens, not 3")
        place(lang, "mac", files)


def play(src):
    langs(sorted(glob.glob(os.path.join(src, "*", "*", ""))))  # every size's, before any is filed
    for size, folder in PLAY.items():
        for d in langs(sorted(glob.glob(os.path.join(src, size, "*", "")))):
            lang, files = os.path.basename(os.path.dirname(d)), sorted(glob.glob(os.path.join(d, "*.png")))
            if len(files) != 4:
                sys.exit(f"{lang}: {len(files)} {size} screens, not 4")
            place(lang, folder, files, play=True)


if __name__ == "__main__":
    kind, src = sys.argv[1], sys.argv[2]
    {"ios": lambda: ios(src, sys.argv[3] if len(sys.argv) > 3 else ""), "mac": lambda: mac(src), "play": lambda: play(src)}[kind]()

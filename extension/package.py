#!/usr/bin/env python3
"""Package the extension for Chrome and Firefox from this one source tree.

    python3 extension/package.py [N]   # N: test build number

The WebAssembly is web/pkg's, committed and checked by CI against the source (wasm/build.sh web writes it): a
separate extension/pkg left over from an older build once made a test build whose background never started.

Writes extension/dist/{chrome,firefox}/ (load either unpacked) and
plaintext-chrome-<v>.zip / plaintext-firefox-<v>.xpi (unsigned).
With N the manifest version is 0.1.0.N, so each test build has its own.

Both carry the full view, app.html: the web app (web/) packaged whole, with this
extension's own wasm and no code from anywhere else, which web/core.js runs on
the extension's accounts and unlocked session (DESIGN "The extension's full view").

    python3 extension/package.py store VERSION   # the stores' builds (release.yml)

The store builds carry VERSION (the release's, such as 0.1.6) and leave out the `key`, which
the Chrome Web Store refuses; Edge Add-ons takes the same zip. extension/store/ has the listing.

    python3 extension/package.py safari OUT   # the Safari extension's files, into OUT

The Safari extension is built into the Mac app by Xcode (apple/), which runs the
last form. It needs no WebAssembly: safari.js asks the app, which holds the vaults.
"""
import json
import pathlib
import re
import shutil
import sys
import zipfile

here = pathlib.Path(__file__).resolve().parent
dist = here / "dist"
build = sys.argv[1] if len(sys.argv) > 1 else None
SAFARI = ["safari.js", "content.js", "own-frame.js", "popup.html", "popup.js", "popup.css", "picker.html", "picker.js", "picker.css", "lib", "icons", "_locales"]


def safari(m):
    m = json.loads(json.dumps(m))
    # App Store Connect refuses the Mac app's upload over a longer one (tools/i18n.py checks every language's).
    if any(len(json.loads(f.read_text())["description"]["message"]) > 112 for f in here.glob("_locales/*/messages.json")):
        sys.exit("the Safari extension's description must be 112 characters or fewer")
    # No settings page: the Mac app's Settings has what Safari's Plaintext needs (signing in on pages, too).
    for k in ("minimum_chrome_version", "version_name", "options_ui", "optional_permissions"):
        m.pop(k, None)
    # The account picker's frame (picker.html), which pages load. Safari's address for it is already this Mac's own
    # random one, and Safari knows no `use_dynamic_url`, as Firefox doesn't.
    m["web_accessible_resources"] = [{k: v for k, v in w.items() if k != "use_dynamic_url"} for w in m["web_accessible_resources"]]
    m["background"] = {"scripts": ["safari.js"], "type": "module", "persistent": False}
    # activeTab: Safari grants hosts per site, so opening the popup grants this tab. Safari lets no extension answer
    # its own sign-in box (webRequest).
    m["permissions"] = [p for p in m["permissions"] if p not in ("offscreen", "unlimitedStorage", "contextMenus", "idle", "webRequest", "webRequestAuthProvider")] + ["nativeMessaging", "activeTab"]
    # No network and no WebAssembly: everything goes through the app. Web pages may frame the picker (only it is
    # web-accessible), as in Chrome and Firefox.
    m["content_security_policy"]["extension_pages"] = "default-src 'self'; script-src 'self'; connect-src 'none'; img-src 'self'; style-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'self' https: http:"
    return m


if build == "safari":
    out = pathlib.Path(sys.argv[2])  # the appex's Resources: other files there stay
    for f in SAFARI:
        src, dst = here / f, out / f
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copytree(src, dst, dirs_exist_ok=True) if src.is_dir() else shutil.copy2(src, dst)
    (out / "manifest.json").write_text(json.dumps(safari(json.loads((here / "manifest.json").read_text())), indent=2) + "\n")
    sys.exit(0)
FILES = ["manifest.json", "background.js", "content.js", "own-frame.js", "passkeys.js", "passkeys-relay.js", "popup.html", "popup.js", "popup.css", "setup.html", "setup.js",
         "setup.css", "picker.html", "picker.js", "picker.css", "offscreen.html", "offscreen.js", "lib", "_locales", "icons"]

# The full view: the web app's files, as web/ has them, beside the extension's lib/ they import.
WEB = {f: f for f in ("app.js", "core.js", "style.css", "favicon.svg", "pkg/plaintext_wasm.js", "pkg/plaintext_wasm_bg.wasm")}


def app_page():
    """web/index.html as an extension page: the manifest's CSP instead of its own (which pins the hashed files the
    web build publishes), so no import map (an inline script, which extension pages refuse) and no wasm pin."""
    page = (here.parent / "web/index.html").read_text()
    for pattern in (r'<meta http-equiv="Content-Security-Policy"[^>]*>\n', r'<script type="importmap"></script>\n', r'<meta name="plaintext-wasm">\n'):
        page, n = re.subn(pattern, "", page)
        if n != 1:
            sys.exit(f"web/index.html no longer has what package.py takes out of it: {pattern}")
    if "<script>" in page or "<script type=\"importmap\"" in page:
        sys.exit("web/index.html has an inline script, which extension pages refuse")
    return page


base = json.loads((here / "manifest.json").read_text())
# Pins the Chrome build's id (oiedliedmgidafknmdphlncdppjdiapb) wherever it's loaded from, so the desktop apps'
# native-messaging manifests can name it (allowed_origins takes no wildcards). Firefox has its gecko id below.
# The Web Store refuses a `key` and gives its own id: drop it from that upload and add that id to the manifests.
CHROME_KEY = "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAueReBc2w/fiFd754HaKPVr/pNMMKtGUMnUJB89BqGVD+6YP3rvnUIZ9EtxITXq5V+rN1YUXsUA7JhJvdQSlgKGZE/ANY1cJf5l+//2SUXu7K9GEPJiVFJop6kfuH3n0tkb5uHS7OBsuvi3f3IJflT3ScQVzwLsCHD6gduGNqyyErkfP0y558DBs8u1Y1e07zxVzNh2O8P5QssqLczVn2QgvEI9VT/sXHrwsAYJ1Ykp9lsGZpNkPpu+h5F3XzMcWTDHkEqBFCJOnZ3nHldY/GkD10yXKxK4QXwnJneM+ykMxhM7MsEAYhzvtCvAX+SfPtVyOn/NpNlBO9Yu4/J+t6DwIDAQAB"
store = build == "store"
if store:
    base["version"] = sys.argv[2]
    if not all(n.isdigit() and int(n) < 65536 for n in base["version"].split(".")) or base["version"].count(".") > 3:
        sys.exit(f"store versions are one to four numbers, not {base['version']}")
elif build:
    base["version"] = f"{base['version']}.{int(build)}"
    base["version_name"] = f"{base['version'].rsplit('.', 1)[0]}-test.{int(build)}"


def firefox(m):
    m = json.loads(json.dumps(m))
    m.pop("minimum_chrome_version")
    m.pop("version_name", None)
    # Firefox runs background scripts in an event page, which has the DOM
    # (and so the clipboard) that Chrome's service worker borrows an offscreen page for.
    m["background"] = {"scripts": ["background.js"], "type": "module"}
    m["permissions"] = [p for p in m["permissions"] if p != "offscreen"]
    # The account picker's frame (picker.html) is reachable from pages in Firefox too, at the add-on's own random
    # moz-extension:// address; Firefox has no per-session `use_dynamic_url` (its address is already this
    # profile's own), and `web-ext lint` refuses the key.
    m["web_accessible_resources"] = [{k: v for k, v in w.items() if k != "use_dynamic_url"} for w in m["web_accessible_resources"]]
    # What the vaults hold (logins, cards, identities) leaves the browser, encrypted, for the server the person signs in
    # to: AMO counts that as transmitting it whoever can read it, and Firefox asks for consent when installing.
    m["browser_specific_settings"] = {"gecko": {"id": "plaintext@getplaintext.org", "strict_min_version": "140.0",
                                                "data_collection_permissions": {"required": ["authenticationInfo", "financialAndPaymentInfo", "personallyIdentifyingInfo"]}},
                                    # Firefox for Android: AMO marks a version compatible with it when this is here. It has no
                                    # keyboard shortcuts, toolbar menu or native messaging, which the scripts check for.
                                    "gecko_android": {"strict_min_version": "142.0"}}
    return m


version = base.get("version_name", base["version"])
for old in dist.glob("plaintext-*"):  # so nothing picks up an earlier build's archive
    old.unlink()
for name, manifest, skip, ext in [("chrome", base if store else {**base, "key": CHROME_KEY}, set(), "zip"), ("firefox", firefox(base), {"offscreen.html", "offscreen.js"}, "xpi")]:
    out = dist / name
    shutil.rmtree(out, ignore_errors=True)
    for f in FILES:
        if f in skip:
            continue
        src, dst = here / f, out / f
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copytree(src, dst) if src.is_dir() else shutil.copy2(src, dst)
    (out / "pkg").mkdir(exist_ok=True)
    for f, to in WEB.items():
        shutil.copy2(here.parent / "web" / f, out / to)
    # The built-in brand logos' credits (Font Awesome's CC BY asks for them): the wasm carries the logos.
    shutil.copy2(here.parent / "client/brands/LICENSE.md", out / "BRANDS.md")
    (out / "app.html").write_text(app_page())
    (out / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    archive = dist / f"plaintext-{name}-{version}.{ext}"
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as z:
        for p in sorted(out.rglob("*")):
            if p.is_file():
                info = zipfile.ZipInfo(str(p.relative_to(out)), date_time=(1980, 1, 1, 0, 0, 0))
                info.compress_type = zipfile.ZIP_DEFLATED
                info.external_attr = 0o644 << 16
                z.writestr(info, p.read_bytes())
    print(archive)

#!/usr/bin/env python3
"""Submits a release's extension to one store (release.yml runs it, after `package.py store VERSION`):

    python3 extension/store/publish.py chrome|firefox|edge VERSION
    python3 extension/store/publish.py firefox-signed VERSION   # after `package.py store VERSION.1`
    python3 extension/store/publish.py firefox-listing [--dry-run]
    python3 extension/store/publish.py source OUT.zip

A newer release replaces an older version still waiting for review in Chrome, but not on AMO, where the wait starts
over with each new version: there the one in the queue stays, and the first release after its review goes in. Rerunning
a release that Chrome or AMO already has changes nothing (Edge refuses the same version twice, which fails the job).
`firefox-signed` has AMO sign a copy outside the listing, for the release's own files. Firefox also gets
the source (the files SOURCES names, which `source` writes), since the package holds the core compiled to WebAssembly, and each
version carries the previous one's reviewer notes (the build steps and the reviewer account's sign-in), read
from AMO and sent back unprinted, so that account's details live only in the stores. Each Firefox release also sends
AMO the listing's summary and description in every language AMO takes, which leaves out ar, hi, id and th
(`firefox-listing`, which --dry-run only prints).
"""
import base64, hashlib, hmac, json, os, subprocess, sys, tempfile, time, uuid
from urllib.error import HTTPError
from urllib.request import Request, urlopen

DIST = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "dist")
AMO = "https://addons.mozilla.org/api/v5/addons/"
ADDON = AMO + "addon/plaintext%40getplaintext.org/"
EDGE = "https://api.addons.microsoftedge.microsoft.com/v1/products/"
HERE = os.path.dirname(os.path.abspath(__file__))
# i18n/ code -> (AMO locales, _locales folder). AMO takes only its production languages (PROD_LANGUAGES in
# addons-server's olympia/core/languages.py), which leave out ar, hi, id and th: those see the English listing there.
AMO_LOCALES = {"en": (["en-US"], "en"), "de": (["de"], "de"), "es": (["es-ES", "es-MX", "es-AR", "es-CL"], "es"),
               "fr": (["fr"], "fr"), "it": (["it"], "it"), "ja": (["ja"], "ja"), "ko": (["ko"], "ko"), "nl": (["nl"], "nl"),
               "pl": (["pl"], "pl"), "pt-BR": (["pt-BR"], "pt_BR"), "pt-PT": (["pt-PT"], "pt_PT"), "ru": (["ru"], "ru"),
               "sv": (["sv-SE"], "sv"), "tr": (["tr"], "tr"), "uk": (["uk"], "uk"), "vi": (["vi"], "vi"),
               "zh-Hans": (["zh-CN"], "zh_CN"), "zh-Hant": (["zh-TW"], "zh_TW")}


def call(url, auth, method="GET", body=None, content_type="application/json", missing=False, headers=None, raw=False):
    if isinstance(body, dict):
        body = json.dumps(body).encode()
    req = Request(url, data=body, method=method, headers={"Authorization": auth, "Content-Type": content_type, **(headers or {})})
    try:
        with urlopen(req, timeout=300) as r:
            return r if raw else json.loads(r.read() or b"{}")
    except HTTPError as e:
        if missing and e.code == 404:
            return None
        sys.exit(f"{method} {url} -> {e.code}: {e.read()[:2000].decode(errors='replace')}")


def older(a, b):
    return tuple(map(int, a.split("."))) < tuple(map(int, b.split(".")))


def chrome(version):
    auth = "Bearer " + os.environ["GOOGLE_ACCESS_TOKEN"]
    name = f"publishers/{os.environ['CHROME_PUBLISHER_ID']}/items/{os.environ['CHROME_ITEM_ID']}"
    base = "https://chromewebstore.googleapis.com/v2/" + name
    status = call(base + ":fetchStatus", auth)
    # Holds no secrets, and shows what Chrome reports when a check below doesn't match what it should.
    print("Chrome status:", json.dumps({k: status.get(k) for k in ("publishedItemRevisionStatus", "submittedItemRevisionStatus", "lastAsyncUploadState")}))
    for key in ("submittedItemRevisionStatus", "publishedItemRevisionStatus"):
        rev = status.get(key) or {}
        if version in [c.get("crxVersion") for c in rev.get("distributionChannels", [])] and rev.get("state") in ("PENDING_REVIEW", "STAGED", "PUBLISHED"):
            return print(f"Chrome already has {version}: {rev.get('state')}")
    pending = status.get("submittedItemRevisionStatus") or {}
    if pending.get("state") == "PENDING_REVIEW":
        versions = [c.get("crxVersion") for c in pending.get("distributionChannels", [])]
        # Never cancel a review without knowing it's of an older version.
        if not versions or not all(v and older(v, version) for v in versions):
            sys.exit(f"Chrome is reviewing {versions}, which is not older than {version}")
        call(base + ":cancelSubmission", auth, method="POST", body={})
        for _ in range(60):  # Chrome refuses a new publish until the cancelled review is gone
            if (call(base + ":fetchStatus", auth).get("submittedItemRevisionStatus") or {}).get("state") != "PENDING_REVIEW":
                break
            time.sleep(10)
        else:
            sys.exit("Chrome still shows the cancelled review after 10 minutes; rerun this job later")
    # A 400 "You may not edit or publish an item that is in review" means a review the status above didn't show
    # (as with 0.1.6, submitted in the dashboard): wait for it, or cancel it in the dashboard, then rerun this job.
    with open(os.path.join(DIST, f"plaintext-chrome-{version}.zip"), "rb") as f:
        up = call("https://chromewebstore.googleapis.com/upload/v2/" + name + ":upload", auth, method="POST", body=f.read(), content_type="application/zip")
    state = up.get("uploadState")
    for _ in range(30):
        if state != "IN_PROGRESS":
            break
        time.sleep(10)
        state = call(base + ":fetchStatus", auth).get("lastAsyncUploadState")
    if state != "SUCCEEDED":
        sys.exit(f"Chrome upload ended {state}: {up}")
    # A 400 here says only "does not meet the requirements": the dashboard's Submit for review gives the reason.
    res = call(base + ":publish", auth, method="POST", body={"publishType": "DEFAULT_PUBLISH", "deployInfos": [{"deployPercentage": 100}]})
    if res.get("state") not in ("PENDING_REVIEW", "PUBLISHED"):
        sys.exit(f"Chrome publish returned {res}")
    print(f"Chrome {version}: {res['state']}")


def amo_auth():
    enc = lambda o: base64.urlsafe_b64encode(json.dumps(o, separators=(",", ":")).encode()).rstrip(b"=")
    now = int(time.time())
    data = enc({"alg": "HS256", "typ": "JWT"}) + b"." + enc({"iss": os.environ["AMO_JWT_ISSUER"], "jti": uuid.uuid4().hex, "iat": now, "exp": now + 300})
    sig = base64.urlsafe_b64encode(hmac.new(os.environ["AMO_JWT_SECRET"].encode(), data, hashlib.sha256).digest()).rstrip(b"=")
    return "JWT " + (data + b"." + sig).decode()


def multipart(fields, files):
    boundary = uuid.uuid4().hex
    out = b""
    for k, v in fields.items():
        out += f'--{boundary}\r\nContent-Disposition: form-data; name="{k}"\r\n\r\n{v}\r\n'.encode()
    for k, path in files.items():
        with open(path, "rb") as f:
            out += f'--{boundary}\r\nContent-Disposition: form-data; name="{k}"; filename="{os.path.basename(path)}"\r\nContent-Type: application/zip\r\n\r\n'.encode() + f.read() + b"\r\n"
    return out + f"--{boundary}--\r\n".encode(), "multipart/form-data; boundary=" + boundary


def amo_upload(xpi, channel):
    """Uploads and validates an xpi, returning the upload's uuid."""
    body, kind = multipart({"channel": channel}, {"upload": xpi})
    upload = call(AMO + "upload/", amo_auth(), method="POST", body=body, content_type=kind)
    for _ in range(60):
        upload = call(AMO + "upload/" + upload["uuid"] + "/", amo_auth())
        if upload.get("processed"):
            break
        time.sleep(10)
    if not upload.get("valid"):
        sys.exit(f"AMO validation failed: {json.dumps(upload.get('validation'))[:3000]}")
    return upload["uuid"]


# What the package builds from, and no more: reviewers refuse a submission whose sources hold files it has no use for.
# Compiled files (web/pkg) and generated ones (docs/app) stay out, as the build writes them. Of the workspace's crates
# that aren't in the WebAssembly, only what cargo needs to read the workspace.
SOURCES = ["Cargo.toml", "Cargo.lock", "LICENSE", "core/Cargo.toml", "core/LICENSE", "core/src", "client/Cargo.toml", "client/LICENSE", "client/brands",
           "client/src", "wasm/Cargo.toml", "wasm/build.sh", "wasm/web.sh", "wasm/src", "web", "extension", "server/Cargo.toml", "server/src/lib.rs",
           "cli/Cargo.toml", "cli/build.rs", "cli/src/main.rs", "ffi/Cargo.toml", "ffi/src/lib.rs", "host/Cargo.toml", "host/src/lib.rs", "host/src/main.rs",
           "android/bindgen/Cargo.toml", "android/bindgen/src/main.rs",
           ":!*/tests.rs", ":!*/tests/*", ":!web/pkg", ":!extension/store", ":!extension/test", ":!extension/TESTING.md", ":!*/.gitignore"]


def source_zip(path):
    """The sources of the package, which build it byte for byte: release.yml builds the submitted one from them."""
    subprocess.run(["git", "archive", "--format=zip", "-o", os.path.abspath(path), "HEAD", *SOURCES], check=True)
    return path


def amo_versions():
    """Every version, newest first"""
    return call(ADDON + "versions/?filter=all_with_unlisted&page_size=50", amo_auth())["results"]


def amo_submit(version, channel, versions):
    """A new version with its sources and the reviewer notes of an earlier one, which AMO shows only their author"""
    listed = [v for v in versions if v.get("channel") == "listed"]
    notes = next((n for n in (call(ADDON + f"versions/{v['id']}/", amo_auth()).get("approval_notes") for v in listed[:5]) if n), "")
    if not notes:
        sys.exit("No earlier version has reviewer notes to carry over; submit this one by hand with them")
    uuid_ = amo_upload(os.path.join(DIST, f"plaintext-firefox-{version}.xpi"), channel)
    body, kind = multipart({"upload": uuid_, "license": "MIT", "approval_notes": notes}, {"source": source_zip(os.path.join(tempfile.mkdtemp(), f"plaintext-source-{version}.zip"))})
    res = call(ADDON + "versions/", amo_auth(), method="POST", body=body, content_type=kind)
    if not res.get("approval_notes"):
        sys.exit(f"AMO created {version} without the reviewer notes: add them by hand at https://addons.mozilla.org/developers/")
    print(f"AMO {version}: {res.get('file', {}).get('status')}")


def firefox(version):
    have = call(ADDON + f"versions/v{version}/", amo_auth(), missing=True)
    if have:
        if have.get("channel") == "listed" and not have.get("is_disabled") and have.get("file", {}).get("status") in ("public", "unreviewed"):
            listing_after_release()
            return print(f"AMO already has {version}")
        sys.exit(f"AMO has {version} unlisted, disabled or rejected, so it can't be submitted for listing; release a new version")
    versions = amo_versions()
    # AMO's reviewers take what has waited longest, and a new version takes the old one's place with a wait of its own:
    # with a release every day or two, none was ever looked at.
    waiting = [v["version"] for v in versions if v.get("channel") == "listed" and v.get("file", {}).get("status") == "unreviewed" and not v.get("is_disabled")]
    if waiting:
        return print(f"::warning::AMO is still reviewing {waiting[0]}, which keeps its place in the queue: {version} isn't submitted")
    amo_submit(version, "listed", versions)
    listing_after_release()


def firefox_signed(version):
    """AMO's signature on the same extension outside the listing, as {version}.1, since a version number there is for one
    channel only. Written to dist/ once it's signed, which takes minutes, or days when a person looks at it: then the
    release goes out without it, and running this again later fetches it."""
    mine = version + ".1"
    if not call(ADDON + f"versions/v{mine}/", amo_auth(), missing=True):
        amo_submit(mine, "unlisted", amo_versions())
    for _ in range(20):
        file = call(ADDON + f"versions/v{mine}/", amo_auth())["file"]
        if file["status"] != "unreviewed":
            break
        time.sleep(15)
    if file["status"] != "public":
        return print(f"::warning::AMO hasn't signed {mine}: {file['status']}")
    with urlopen(Request(file["url"], headers={"Authorization": amo_auth()}), timeout=300) as f:
        xpi = f.read()
    if file["hash"] != "sha256:" + hashlib.sha256(xpi).hexdigest():
        sys.exit(f"{file['url']} isn't the file AMO describes")
    path = os.path.join(DIST, f"plaintext-firefox-{version}-signed.xpi")
    with open(path, "wb") as f:
        f.write(xpi)
    print(path)


def firefox_listing(dry=False):
    """The AMO listing's summary (the manifest's description) and description (listing/<code>.txt) in every language AMO
    takes (not ar, hi, id or th)"""
    summary, description = {}, {}
    for code, (locales, folder) in AMO_LOCALES.items():
        with open(os.path.join(HERE, "..", "_locales", folder, "messages.json"), encoding="utf-8") as f:
            text = json.load(f)["description"]["message"]
        with open(os.path.join(HERE, "listing", code + ".txt"), encoding="utf-8") as f:
            long = f.read().strip()
        for locale in locales:
            summary[locale], description[locale] = text, long
    if dry:
        return print(f"Would send AMO the summary and description in {len(summary)} languages: {', '.join(summary)}")
    call(ADDON, amo_auth(), method="PATCH", body={"summary": summary, "description": description})
    print(f"AMO listing: {len(summary)} languages")


def listing_after_release():
    """The version is in by now, so a refused listing only warns: `publish.py firefox-listing` sends it again"""
    try:
        firefox_listing()
    except (SystemExit, OSError) as e:  # an HTTP refusal, or a network error call() doesn't catch
        print(f"::warning::AMO didn't take the listing: {e}")


def edge(version):
    """Edge Add-ons API v1.1: the package goes into the draft, then the draft is submitted."""
    auth, headers = "ApiKey " + os.environ["EDGE_API_KEY"], {"X-ClientID": os.environ["EDGE_CLIENT_ID"]}
    product = EDGE + os.environ["EDGE_PRODUCT_ID"]

    def wait(url):
        for _ in range(60):
            op = call(url, auth, headers=headers)
            if op.get("status") != "InProgress":
                return op
            time.sleep(10)
        sys.exit(f"Edge is still working on {url}")

    with open(os.path.join(DIST, f"plaintext-chrome-{version}.zip"), "rb") as f:
        r = call(product + "/submissions/draft/package", auth, method="POST", body=f.read(), content_type="application/zip", headers=headers, raw=True)
    op = wait(product + "/submissions/draft/package/operations/" + r.headers["Location"].rsplit("/", 1)[-1])
    if op.get("status") != "Succeeded":
        sys.exit(f"Edge upload ended {op}")
    # No `notes`: they'd replace the certification notes (the reviewer account) set in Partner Center.
    r = call(product + "/submissions", auth, method="POST", body={}, headers=headers, raw=True)
    op = wait(product + "/submissions/operations/" + r.headers["Location"].rsplit("/", 1)[-1])
    # A submission still in review answers with an error saying so; a newer release then waits for that review.
    if op.get("status") != "Succeeded":
        sys.exit(f"Edge submission ended {op}")
    print(f"Edge {version}: submitted")


if __name__ == "__main__":
    if sys.argv[1] == "firefox-listing":
        firefox_listing("--dry-run" in sys.argv)
    elif sys.argv[1] == "source":
        source_zip(sys.argv[2])
    else:
        {"chrome": chrome, "firefox": firefox, "firefox-signed": firefox_signed, "edge": edge}[sys.argv[1]](sys.argv[2])

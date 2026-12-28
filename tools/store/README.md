# Store listings in every language

The listings live in the repo, in English and in the 21 languages of `i18n/` (the same rules and glossary,
`i18n/GLOSSARY.md`):

| Store | Texts | Sent by |
| --- | --- | --- |
| App Store (iPhone, iPad and Mac) | `appstore/listing.md` (en-US), `appstore/<locale>/listing.md` | `listings.py appstore`, by hand at each release |
| Google Play | `fastlane/metadata/android/<language>/` (F-Droid reads it too) | `listings.py play`, by hand |
| Firefox Add-ons | `extension/store/listing/<code>.txt` and the summaries in `extension/_locales/`; AMO doesn't take ar, hi, id or th, which see the English | release.yml's firefox job (`publish.py firefox-listing`) |
| Chrome Web Store, Edge Add-ons | the same files | their dashboards, by hand |
| Microsoft Store (the Windows app) | `windows/store/listing/<code>.md` | `msstore.py <folder>`, then Partner Center's Import listings |

`es-MX` (App Store) and `es-419` (Play) are copies of the Spanish, for Latin America. `python3 tools/store/check.py`
(run in CI) checks every language is there, within each store's limits, and keeps the English URLs and numbers.

`listings.py`, `appstore.py`, `play.py` and `notes.py` are copies of the shared release scripts in absplus (this
`listings.py` adds the iPhone Duo screenshot set). Only what differs from the store is sent, and `--dry-run` sends
nothing.

## App Store

A localization can only change on a version that isn't live yet, so the listing goes on the release's version and
ships with it: once the release has made its App Store versions, and before they go to review, run for each platform

    export APP_STORE_APP_ID=6840159660 ASC_KEY_ID=3FT23S9NSM ASC_ISSUER_ID=a18f42ff-6c44-410c-badf-50b11de8dbb8
    python3 tools/store/listings.py appstore --dry-run
    python3 tools/store/listings.py appstore
    ASC_PLATFORM=MAC_OS python3 tools/store/listings.py appstore

with the key at `~/.appstoreconnect/private_keys/AuthKey_3FT23S9NSM.p8`, as for `apple/release.sh`. With no version
being prepared it starts the next one itself, so whoever submits the release must attach the build to that version
instead of creating another (App Store Connect allows only one version being prepared, and refuses a second with a
409). The Name and Subtitle go on the app info that the new version opens. Neither may say anything
Apple can read as a price: App Review refused the subtitle "Open source and post-quantum" under 2.3.7 (2026-12-28), so
"open source" belongs in the description only. An update needs What's New in every
localization before it can go to review, and nothing here sets it (`appstore.py` can, but Plaintext's releases don't
run it), so set each locale's when submitting: in English, or from
`fastlane/metadata/android/<language>/changelogs/`. Keywords are counted in characters; if Apple refuses one as too
long, shorten it and run this again (it sends only what still differs). The screenshots go from
`appstore/screenshots/<locale>/` (6.9" iPhone), `ipad-13/`, `duo/` and `mac/`. English has none in the repo, so its sets
in App Store Connect stay as they are.

## Google Play

    PLAY_PACKAGE=com.borodutch.plaintext ~/code/ops/bin/vault-exec.mjs \
      --item "Plaintext: Google Play publisher service account (plaintext-play@getplaintext)" --field password \
      --env PLAY_SERVICE_ACCOUNT_JSON -- python3 tools/store/listings.py play --dry-run

It also makes Play's screenshots and feature graphic match `images/` in each language folder, English included:
en-US has the F-Droid screenshots (phone, 7" and 10"), so a committing run replaces Play's live English screenshots
with those wherever they differ. Read the `--dry-run` output first; it names every screenshot set it would replace. Committing sends the listings to review, and managed
publishing then waits for Publish in Play Console. That service account (made for this, separate from the server's
plaintext-server) has View app information, both Release permissions and Manage store presence on Plaintext only.

## Screenshots

Every language has its own, of the app in that language with the demo items' names in it too (`demo.json`, through
`demo.py`). The scripts sign in once and go through the languages; `shots.py` files what they take, and `check.py`
checks each set's count and sizes:

    STORE=1 STORE_LANGS="ar de …" apple/autofill.sh <iPhone 6.9" simulator> <dir>     && python3 tools/store/shots.py ios <dir>
    STORE=1 STORE_LANGS="ar de …" apple/autofill.sh <13" iPad simulator> <dir>        && python3 tools/store/shots.py ios <dir> ipad-13
    STORE=1 STORE_LANGS="ar de …" HINGE=<duo-hinge> apple/autofill.sh <iPhone Duo> <dir> && python3 tools/store/shots.py ios <dir> duo
    SHOT_LANGS="ar de …" apple/mac-store-shots.sh <dir>                                && python3 tools/store/shots.py mac <dir>
    android/store-shots.py <emulator> <dir> ar de …                                    && python3 tools/store/shots.py play <dir>
    CHROME_PATH=<Chrome for Testing> node extension/store/shots.mjs [ar de …]   (the browser stores', into extension/store/shots/)

apple/TESTING.md has the simulators' setup (status bar at 9:41, building `duo-hinge`); `android/store-shots.py` needs the
debug APK built first, and `shots.mjs` the local server and the packaged extension (its header has the commands). The
Spanish goes to es-MX and es-419 as well.

## Chrome Web Store and Edge Add-ons

The Chrome Web Store offers a listing language for each language in the published package's `_locales/`, so after the
first release that has them, paste `extension/store/listing/<code>.txt` as each language's description in the
[dashboard](https://chrome.google.com/webstore/devconsole) (Store listing → language) and replace that language's
screenshots with the five in `extension/store/shots/<code>/`; the summary comes from the package.

Edge reads only the package's default language, since the manifest's `name` is plain text rather than a `__MSG_`
key, and that is on purpose: Edge would otherwise need a description and logo in every language before it takes the
release job's next submission. Add each language by hand in Partner Center (Edge → the extension → Store listings →
Add a language), paste its description, upload its screenshots from `extension/store/shots/<code>/`, and duplicate
the logo to it; the short description stays the English one. The English listings of both stores take
`extension/store/shots/en/` in place of the screenshots they have now.

## Microsoft Store

The Windows app's submissions, and what Microsoft refused, are in windows/store/README.md. Its listing is in `windows/store/listing/`, one file per language,
and `python3 tools/store/msstore.py <folder>` turns them into a folder that Partner Center's Import listings takes in
one go (windows/store/README.md has the rest of the submission). The MSIX declares English and the same 21 languages (check.py makes sure), so Partner
Center shows a listing for each of them as soon as the package is uploaded.

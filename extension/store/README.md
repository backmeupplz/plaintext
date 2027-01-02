# The extension in the stores

One listing serves the Chrome Web Store, Firefox Add-ons (AMO), Edge Add-ons and Opera add-ons. Releases reach them through
`.forgejo/workflows/release.yml` (the `chrome`, `firefox` and `edge` jobs, which run `extension/store/publish.py`
once the repo variables `CHROME_ITEM_ID`, `AMO_LISTED` and `EDGE_PRODUCT_ID` say each listing exists), and Opera's
by hand (below);
the listing itself, the screenshots and the privacy answers are kept in each store's dashboard, from this file.

| Store | Listing | Id |
| --- | --- | --- |
| Chrome Web Store | [gnnkojaoiihmpgkdnoakmeoiolfecnho](https://chromewebstore.google.com/detail/gnnkojaoiihmpgkdnoakmeoiolfecnho), 0.1.34 live; 0.1.36 is uploaded (0.1.35 was never sent) and waits for the new permissions' justification in the dashboard (2027-01-01) | `gnnkojaoiihmpgkdnoakmeoiolfecnho` |
| Firefox Add-ons | [plaintext-passwords](https://addons.mozilla.org/firefox/addon/plaintext-passwords/) (add-on 3160438), not public yet: 0.1.32 in review since 2026-12-29. Versions from 0.1.6 (2026-12-09) on were replaced in the queue by the next release before a review; 0.1.31 was taken out by hand on 2026-12-29 so that 0.1.32 could go in and stay | `plaintext@getplaintext.org` |
| Edge Add-ons | [iifgpbmpdfbmkfomjldgpdnhejollefe](https://microsoftedge.microsoft.com/addons/detail/iifgpbmpdfbmkfomjldgpdnhejollefe) (product d972282c-e544-4a2f-84cd-35918e8b9be0, Store ID 0RDCKBFFJCNL), 0.1.27 live, 0.1.31 in review since 2026-12-29 (the release job can't publish while a submission is in progress) | `iifgpbmpdfbmkfomjldgpdnhejollefe` |
| Opera add-ons | [plaintext](https://addons.opera.com/extensions/details/plaintext/) (package 310595), not public yet: 0.1.36 in moderation since 2027-01-01. None of the 24 versions sent since 2026-12-15 has been published | `hkhblccfbkjfhlmcdpkcdabggjnejhfd` |

The Chrome, Edge and Opera stores each give the extension an id of their own, and its `chrome-extension://<id>/` origin
goes next to the pinned one in `linux/src/native.rs`, `windows/App/ClientPipe.cs` and `apple/Plaintext/Bridge.swift`
(and its test, `apple/PlaintextTests/BridgeTests.swift`),
or the store build can't pair with the desktop apps. All three stores' origins are there. The desktop apps write
no native-messaging manifest into an Opera folder of its own yet, since Opera doesn't document where it looks:
try pairing in Opera once its listing is live before adding one.

Each new version starts AMO's wait over, and people get the longest waiting first, so while one is in review the
`firefox` job leaves it alone and the first release after that review goes in. Until 0.1.31 each release took the
place of the one before, so none was reviewed. The unlisted 0.1.6.1, which nothing replaced, was signed on 2026-12-23.

Each release also has `plaintext-firefox-<version>-signed.xpi` once Mozilla has signed it (`firefox-signed`): the same
extension as version `<version>.1`, unlisted, since AMO takes a version number once. Firefox and Zen install only signed
extensions. A copy installed that way isn't updated from the listing by us, so point people at the listing once it's live.

CI publishes to Edge with Partner Center's Publish API: the repo variables `EDGE_PRODUCT_ID` and `EDGE_CLIENT_ID`
and the secret `EDGE_API_KEY`. That key (Key_1) expires on 2027-02-23, so make a new one in Partner Center → Edge →
Publish API before then and replace the secret.

**Opera add-ons** has no upload API, so each release goes there by hand: in the
[developer panel](https://addons.opera.com/developer/package/310595/?tab=versions), upload the release's
`plaintext-chrome-<version>.zip` as a new version, copy the metadata from the previous version, point both source
links and the build instructions at the new tag, and click Submit changes on its General tab. Opera takes at most
three screenshots (`shots/en/1-popup.png`, `2-fill.png` and `5-save.png`) and a 64×64 icon, and the package is set for
Opera's automatic moderation. The reviewers are told, in the add-on's Conversation tab, to create their own trial
account from the popup's Create an account. The developer account is "Opera" in the AI agents vault.

**Firefox for Android** gets the same AMO listing and file: `package.py` declares `gecko_android` in the Firefox
manifest, so AMO marks each new version compatible with Android. Firefox for Android has no keyboard shortcuts, no
toolbar-button menu and no native messaging, so the extension doesn't register those there, settings hide pairing
with the desktop app, and the popup fills the screen. Fill, saving, unlocking with the password and the full view
were checked on Firefox 162 for Android in an emulator (2026-12-15); a security key or passkey couldn't be tried
there. A temporary install (`web-ext run -t firefox-android`) starts without access to websites, unlike an install
from AMO, which asks for it: turn on "Allow for all sites" in the add-on's Permissions to test saving.

## Listing

**Name:** Plaintext

**Summary** (the manifest's description, which the Chrome Web Store shows; 132 characters at most):
Password manager that fills and saves logins, post-quantum encrypted on your devices before servers see them.

**Description:** `listing/en.txt`, and in every other language `listing/<language>.txt` (the codes of `i18n/`).
The Firefox release job sends them to AMO with the summaries in `../_locales/` (AMO has no Arabic, Hindi, Indonesian
or Thai); the Chrome Web Store and Edge take them in their dashboards (see `tools/store/README.md`).

**Homepage:** https://getplaintext.org
**Support:** support@borodutch.com, https://getplaintext.org/docs/extension/
**Privacy policy:** https://getplaintext.org/privacy/
**Category:** Chrome Web Store: Make Chrome Yours → Privacy & Security. Firefox: Privacy & Security. Edge: Productivity.
**Languages:** English and the 21 of `i18n/` (17 on AMO). **Regions:** all. **License:** MIT. **Price:** the extension is free, but Plaintext Cloud
is a subscription after its trial and the full view links to its Stripe checkout, so the Chrome Web Store's
Distribution tab says "Contains in-app purchases" and AMO's listing has "requires payment" set. A self-hosted server
costs nothing.

**Screenshots** (1280×800, in `shots/<language>/`, English and the 21 of `i18n/`): `1-popup.png` (the popup on a
sign-in page), `2-fill.png` (the login filled into the page), `3-settings.png` (accounts and unlocking in settings),
`4-generator.png` and `5-save.png` (the offer to save a new login). `shots.mjs` takes them from the packaged
extension in each language and frames them with their headlines from `headlines.json`; run it again after a change
to the popup or settings that shows in them, or to a headline (`tools/store/check.py` checks every language has its
five). The Chrome Web Store and Edge take each language's set in its listing language; AMO and Opera have one set, the
English. **Icon:** `extension/icons/128.png`.
**Small promo tile** (440×280, required by the Chrome Web Store): `promo.png`, a screenshot of `promo.html` at that
size.

## Privacy answers

**Single purpose (Chrome):** Plaintext fills, saves and generates logins in the browser from the person's own
end-to-end encrypted Plaintext password vaults.

**Permissions:**
- `storage`: keeps each account's server, username and Secret Key (sealed under the person's password) and the
  encrypted copies of their vaults, so the popup works offline and rollback checks survive restarts. The unlocked
  session lives in session storage, in memory only.
- `unlimitedStorage`: the encrypted vault copies of a large vault can outgrow the default storage quota.
- `scripting`: puts the extension's own content script into a tab that was already open before the extension was
  installed or updated, when the person fills a login there, and into the frames a fill may go to: those of the page's
  own origin and those on its fixed lists of companies' sign-ins and payment providers (it first reads each frame's
  address and whether it shows a login form); and registers the extension's packaged passkey scripts while it is paired with a Plaintext desktop app that answers passkeys through it (the Linux app, and
  the portable Windows app), otherwise only once the person turns on *Save
  and use passkeys with Plaintext* in its settings. It never runs code from anywhere else.
- `alarms`: locks the extension after the idle time the person chose, and clears a copied password from the
  clipboard after the time they chose (90 seconds unless they change it).
- `idle`: locks the extension when the person locks the computer's screen. It reads only whether the screen is
  locked, nothing else.
- `offscreen` (Chrome and Edge): the background service worker has no page to reach the clipboard from, so it opens
  an offscreen document, with the CLIPBOARD reason, only to clear a copied password.
- `contextMenus`: adds Open Plaintext to the toolbar button's own right-click menu, which opens the full app inside
  the extension. It adds nothing to the menus of web pages.
- `clipboardWrite`: the copy buttons for usernames, passwords and one-time codes.
- `webRequest` and `webRequestAuthProvider`: some sites ask for a username and password in the browser's own sign-in
  box (HTTP authentication), which an extension can't fill once it shows. The extension answers that request with the
  login the person saved for the site, or asks which one in its own window. It acts only on the tab's own page, and
  neither changes, blocks nor records any request.
- `nativeMessaging` (optional): asked for only when the person chooses to pair the extension with the Plaintext
  desktop app on the same computer, so the app can unlock it.
- Host permissions and the content script on all http and https sites: a password manager has to find login forms
  on whatever site the person has a login for, fill them (when the person picks a login, or as the page loads when
  one is clearly meant, unless *Sign in automatically* is off) and notice a submitted login to offer saving it. It
  fills in frames of other origins only where they're on its fixed lists: companies' own sign-ins (Apple's in iCloud)
  and payment providers' card fields. The extension also has to reach the Plaintext server the person signs in to, which can be any address,
  since people host their own.

**Remote code:** none. Every script and the WebAssembly core ship in the package, and the content security policy
allows scripts from the extension itself only.

**Data the extension handles (Chrome's form):** authentication information (logins), financial and payment
information (cards) and personally identifiable information (identities), meaning the items in the person's vaults.
They are sent only to the Plaintext server the person signs in to, end-to-end encrypted, to sync their vaults.
If the person turns on Watchtower's breach check, the first five characters of each password's SHA-1 hash go to Have
I Been Pwned's Pwned Passwords range API (k-anonymity: never a password or a full hash).
Location isn't ticked: the full view asks the browser for the position only when the person opens Nearby or presses
*Use my current location*, behind the browser's own question (the manifest has no `geolocation` permission), compares
it with the items there, and sends it nowhere, except inside an item the person puts it in and saves, encrypted like
the rest of the item.
Certify all three: not sold to third parties, not used or transferred for purposes unrelated to the single
purpose, not used to determine creditworthiness or for lending. **Firefox** (the manifest's
`data_collection_permissions`): `authenticationInfo`, `financialAndPaymentInfo` and `personallyIdentifyingInfo`, required.
Logins, cards and identities sync to the person's server, and Mozilla counts that as transmitting them, encrypted or not.

**Reviewer account:** the Chrome, Firefox and Edge reviewers get a ready one (Opera's make their own, above), with logins for two test pages, on
https://vault.getplaintext.org. Make it when submitting (its 14-day trial starts at signup; after that it can still
sign in and fill, but not save): `plaintext signup --server https://vault.getplaintext.org --username extreview`,
then `plaintext add` logins for https://the-internet.herokuapp.com/login (tomsmith / SuperSecretPassword!) and
https://practicetestautomation.com/practice-test-login/ (student / Password123), both public test pages. Its Secret
Key and password go only into the first AMO version's reviewer notes (`publish.py` carries them to later versions,
and authors can read them back through the AMO API) and into the Chrome Web Store's and Edge's test instructions,
never into this repository. The notes also say how to build from source, as below. Once the trial ends, make a
new account and put its details into the next AMO version's notes by hand (`publish.py` carries the newest notes)
and into the other stores' test instructions, so reviewers can still try saving a login.

## Building the submitted package from source

`python3 extension/store/publish.py source OUT.zip` writes the sources Mozilla's reviewers get: only the files the
package builds from, since they refuse a submission with files it has no use for. `release.yml` builds the submitted
package from that archive and nothing else.

The package is the files in `extension/`, the web app's `app.js`, `core.js`, `style.css`, `favicon.svg` and
`index.html` from `web/` (the full view, which `package.py` writes as `app.html`), and `web/pkg/` (as `pkg/`), which the Plaintext core (Rust, in `core/`,
`client/` and `wasm/`) compiles to WebAssembly. Nothing is minified; `pkg/plaintext_wasm.js` is wasm-bindgen's
generated glue for the WebAssembly module.

On Linux x86_64 or an Apple-silicon Mac, with rustup, curl, python3 and sha256sum installed:

    wasm/build.sh web
    python3 extension/package.py store <version>

The first command installs the pinned Rust toolchain (1.100.1, with the wasm32-unknown-unknown target) through
rustup, downloads wasm-bindgen 0.2.130 and binaryen 133 from their GitHub releases (checked against the SHA-256
sums in the script), builds `plaintext-wasm` from the crates pinned in `Cargo.lock` and writes `web/pkg/`.
The second writes `extension/dist/plaintext-firefox-<version>.xpi` and `plaintext-chrome-<version>.zip`, with
fixed timestamps, so both come out byte for byte the same as the submitted files (CI's Linux build and an
Apple-silicon Mac's gave identical archives). On any other system,
`wasm/build.sh` runs itself in a linux/amd64 Docker container.

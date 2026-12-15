# The extension in the stores

One listing serves the Chrome Web Store, Firefox Add-ons (AMO), Edge Add-ons and Opera add-ons. Releases reach them through
`.forgejo/workflows/release.yml` (the `chrome`, `firefox` and `edge` jobs, which run `extension/store/publish.py`
once the repo variables `CHROME_ITEM_ID`, `AMO_LISTED` and `EDGE_PRODUCT_ID` say each listing exists), and Opera's
by hand (below);
the listing itself, the screenshots and the privacy answers are kept in each store's dashboard, from this file.

| Store | Listing | Id |
| --- | --- | --- |
| Chrome Web Store | [gnnkojaoiihmpgkdnoakmeoiolfecnho](https://chromewebstore.google.com/detail/gnnkojaoiihmpgkdnoakmeoiolfecnho), 0.1.6 live since 2026-12-13 | `gnnkojaoiihmpgkdnoakmeoiolfecnho` |
| Firefox Add-ons | [plaintext-passwords](https://addons.mozilla.org/firefox/addon/plaintext-passwords/) (add-on 3160438), 0.1.6 in review since 2026-12-09 | `plaintext@getplaintext.org` |
| Edge Add-ons | [iifgpbmpdfbmkfomjldgpdnhejollefe](https://microsoftedge.microsoft.com/addons/detail/iifgpbmpdfbmkfomjldgpdnhejollefe) (product d972282c-e544-4a2f-84cd-35918e8b9be0, Store ID 0RDCKBFFJCNL), 0.1.7 in review since 2026-12-11 | `iifgpbmpdfbmkfomjldgpdnhejollefe` |
| Opera add-ons | [plaintext](https://addons.opera.com/extensions/details/plaintext/) (package 310595), 0.1.8 in moderation since 2026-12-15 | `hkhblccfbkjfhlmcdpkcdabggjnejhfd` |

The Chrome, Edge and Opera stores each give the extension an id of their own, and its `chrome-extension://<id>/` origin
goes next to the pinned one in `linux/src/native.rs`, `windows/App/ClientPipe.cs` and `apple/Plaintext/Bridge.swift`
(and its test, `apple/PlaintextTests/BridgeTests.swift`),
or the store build can't pair with the desktop apps. All three stores' origins are there. The desktop apps write
no native-messaging manifest into an Opera folder of its own yet, since Opera doesn't document where it looks:
try pairing in Opera once its listing is live before adding one.

An unlisted (self-distributed) 0.1.6.1, built from the v0.1.6 tag with `package.py store 0.1.6.1`, went to AMO
alongside the listed 0.1.6, so that Firefox users could install a signed copy from getplaintext.org while the
listed version waits for review. AMO hadn't signed it yet on 2026-12-10, so it isn't hosted anywhere. Firefox keeps
a copy installed that way on the unlisted channel, which CI doesn't publish to, so it doesn't update itself: once
the listing is live, point people at it instead.

CI publishes to Edge with Partner Center's Publish API: the repo variables `EDGE_PRODUCT_ID` and `EDGE_CLIENT_ID`
and the secret `EDGE_API_KEY`. That key (Key_1) expires on 2027-02-23, so make a new one in Partner Center → Edge →
Publish API before then and replace the secret.

**Opera add-ons** has no upload API, so each release goes there by hand: in the
[developer panel](https://addons.opera.com/developer/package/310595/?tab=versions), upload the release's
`plaintext-chrome-<version>.zip` as a new version, copy the metadata from the previous version, point both source
links and the build instructions at the new tag, and click Submit changes on its General tab. Opera takes at most
three screenshots (`1-popup.png`, `2-fill.png` and `5-save.png`) and a 64×64 icon, and the package is set for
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
Fills and saves logins from Plaintext vaults, post-quantum encrypted on your devices before servers see them.

**Description:**

Plaintext is an open-source password manager that encrypts your vaults on your own devices, with post-quantum cryptography, before anything reaches a server. This extension brings your Plaintext logins into the browser, so you can fill them on the sites they belong to, save new ones as you sign up, and generate strong passwords without leaving the page.

You sign in with an existing Plaintext account, on Plaintext Cloud or on a server you run yourself, using your server address, Secret Key and password. If you don't have an account yet, you can create one in any Plaintext app, in the web app at getplaintext.org, or from the command line.

Filling happens only when you ask for it, either by picking a login in the popup or by pressing Ctrl+Shift+L (Command+Shift+L on a Mac). Plaintext offers a login only on the site it was saved for, never fills inside frames, never gives an https login to a plain http page, and refuses a form that would send your password to a different site. When a site asks for a one-time code, the code fills along with the password.

The popup is built for quick filling, and the whole Plaintext app opens in its own tab from the extension when you want more. Open it from the popup, or right-click the toolbar button and choose Open Plaintext, to browse and search all your vaults, edit every kind of item, create vaults and share them, all running inside the extension on the same unlocked session.

When you sign in somewhere new, the toolbar button shows a badge and the popup offers to save the login, or to update its password if you already have one there. The offer is never drawn inside the page, so a site can neither see it nor imitate it.

You unlock with your password, with a FIDO2 security key such as a YubiKey, or with a passkey on your computer's own authenticator, such as Touch ID or Windows Hello. Plaintext locks itself after the idle time you choose and whenever the browser quits, and it clears a copied password from the clipboard after 90 seconds.

The extension talks only to the Plaintext server you sign in to, with one exception you choose: if you turn on the breach check in Watchtower, it asks Have I Been Pwned about each password by sending only the first five characters of its SHA-1 hash, never the password itself. Your vaults travel encrypted, and the server never learns your password, your Secret Key or what your vaults hold. There are no ads, no analytics and no tracking, and the code is open source under the MIT license at https://github.com/backmeupplz/plaintext.

**Homepage:** https://getplaintext.org
**Support:** support@borodutch.com, https://getplaintext.org/docs/extension/
**Privacy policy:** https://getplaintext.org/privacy/
**Category:** Chrome Web Store: Make Chrome Yours → Privacy & Security. Firefox: Privacy & Security. Edge: Productivity.
**Language:** English. **Regions:** all. **License:** MIT. **Price:** the extension is free, but Plaintext Cloud
is a subscription after its trial and the full view links to its Stripe checkout, so the Chrome Web Store's
Distribution tab says "Contains in-app purchases" and AMO's listing has "requires payment" set. A self-hosted server
costs nothing.

**Screenshots** (1280×800, in this folder): `1-popup.png` (the popup on a sign-in page), `2-fill.png` (the
login filled into the page), `3-settings.png` (accounts and unlocking in settings), `4-generator.png` and
`5-save.png` (the offer to save a new login); `frame.mjs` makes them. **Icon:** `extension/icons/128.png`.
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
  installed or updated, when the person fills a login there, and on Linux registers the extension's packaged
  passkey scripts while it is paired with the Plaintext desktop app. It never runs code from anywhere else.
- `alarms`: locks the extension after the idle time the person chose, and clears a copied password from the
  clipboard after 90 seconds.
- `offscreen` (Chrome and Edge): the background service worker has no page to reach the clipboard from, so it opens
  an offscreen document, with the CLIPBOARD reason, only to clear a copied password.
- `contextMenus`: adds Open Plaintext to the toolbar button's own right-click menu, which opens the full app inside
  the extension. It adds nothing to the menus of web pages.
- `clipboardWrite`: the copy buttons for usernames, passwords and one-time codes.
- `nativeMessaging` (optional): asked for only when the person chooses to pair the extension with the Plaintext
  desktop app on the same computer, so the app can unlock it.
- Host permissions and the content script on all http and https sites: a password manager has to find login forms
  on whatever site the person has a login for, fill them when asked and notice a submitted login to offer saving
  it. The extension also has to reach the Plaintext server the person signs in to, which can be any address,
  since people host their own.

**Remote code:** none. Every script and the WebAssembly core ship in the package, and the content security policy
allows scripts from the extension itself only.

**Data the extension handles (Chrome's form):** authentication information, meaning the logins in the person's
vaults. It is sent only to the Plaintext server the person signs in to, end-to-end encrypted, to sync their vaults.
If the person turns on Watchtower's breach check, the first five characters of each password's SHA-1 hash go to Have
I Been Pwned's Pwned Passwords range API (k-anonymity: never a password or a full hash).
Certify all three: not sold to third parties, not used or transferred for purposes unrelated to the single
purpose, not used to determine creditworthiness or for lending. **Firefox** (the manifest's
`data_collection_permissions`): `authenticationInfo`, required.

**Reviewer account:** the extension can't create accounts, so each store's reviewers get one on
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

The package is the files in `extension/`, the web app's `app.js`, `core.js`, `style.css`, `favicon.svg` and
`index.html` from `web/` (the full view, which `package.py` writes as `app.html`), and `extension/pkg/`, which the Plaintext core (Rust, in `core/`,
`client/` and `wasm/`) compiles to WebAssembly. Nothing is minified; `pkg/plaintext_wasm.js` is wasm-bindgen's
generated glue for the WebAssembly module.

On Linux x86_64 or an Apple-silicon Mac, with rustup, curl, python3 and sha256sum installed:

    wasm/build.sh extension
    python3 extension/package.py store <version>

The first command installs the pinned Rust toolchain (1.99.1, with the wasm32-unknown-unknown target) through
rustup, downloads wasm-bindgen 0.2.130 and binaryen 133 from their GitHub releases (checked against the SHA-256
sums in the script), builds `plaintext-wasm` from the crates pinned in `Cargo.lock` and writes `extension/pkg/`.
The second writes `extension/dist/plaintext-firefox-<version>.xpi` and `plaintext-chrome-<version>.zip`, with
fixed timestamps, so both come out byte for byte the same as the submitted files (CI's Linux build and an
Apple-silicon Mac's gave identical archives). On any other system,
`wasm/build.sh` runs itself in a linux/amd64 Docker container.

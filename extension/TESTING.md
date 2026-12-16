# Testing the Plaintext extension

This is a test build for Chrome and Firefox. It fills logins, saves new ones and generates passwords from the popup, adds and edits logins there too, and opens the whole of Plaintext in a tab of its own: creating an account, every item, vaults, sharing, Watchtower and the account's settings, as the apps have them.

## Install

The test builds are handed over as files, not through a store: `plaintext-chrome-….zip` and `plaintext-firefox-….xpi` in `~/Downloads/plaintext-test/`.

**Chrome (or Chromium, Edge, Brave, Arc):**
1. Unzip `plaintext-chrome-….zip`.
2. Open `chrome://extensions` and turn on **Developer mode** (top right).
3. Click **Load unpacked** and pick the unzipped folder.
4. Pin Plaintext to the toolbar from the puzzle-piece menu.

**Firefox:** the build isn't signed, so Firefox loads it only for the session. Open `about:debugging#/runtime/this-firefox`, click **Load Temporary Add-on…** and pick the `.xpi`. It's removed when Firefox quits. Firefox Developer Edition and Nightly can keep it installed: set `xpinstall.signatures.required` to `false` in `about:config`, then open the `.xpi`.

Settings open by themselves after installing. Later you can reach them from the gear in the popup, or from the extension's **Options**.

## Sign in

Enter the server address, your Secret Key and your password from your Emergency Kit. After that, the Secret Key stays in this browser, encrypted with your password, so unlocking takes only the password.

- The address must be `https://`. Plain `http://` works only for this computer, private networks and `.local`/`.ts.net` names.
- To use several accounts, add each one. A single password unlocks every account that uses it. An account with a different password stays locked, and the popup lists it above your items with its own **Unlock** button.

## What to try

1. **Fill.** Open a site you have a login for and click the Plaintext button. That site's logins come first, under "On *site*". Click **Fill**, or press **⌘⇧L** (Mac) or **Ctrl+Shift+L** (elsewhere) on the page to fill the best match without opening the popup. A login with a one-time code fills the code too when the page asks for one, and on a code step after the password, the same Fill or shortcut fills the code of the login you just used there.
2. **The account picker.** On a login page (a username page, a password page, a one-time-code page) a small list opens under the field with the site's logins. Pick one: Plaintext fills it and presses the page's button, and on a sign-in in steps (username, then password, then a code, as Google does it) it goes through every step by itself. Try ↓ from the field, ↑/↓, Enter and Escape; typing in the field or clicking elsewhere closes it, and the × keeps it closed on that site for a day (the small Plaintext mark in the field still opens it). Locked, it doesn't open by itself; the Plaintext mark in the field opens it with Unlock (paired with the desktop app, that brings up the app to unlock, and nothing else asks; otherwise the popup opens). The list is the extension's own frame: the page can't read or restyle it. Check it in light and dark.
3. **Sign in automatically.** Turn it on in Settings → Signing in. A page with one login saved for it, or one you used there last time, signs in as it opens. With several and none used there yet, the picker asks. A wrong password brings the page back to its form: it must stop there and show the picker, not try again. On Google's 2-Step Verification page the code of the account the page shows is filled and Next pressed. After Sign out on a site, the picker asks instead of signing back in. A page that asks for your password again before deleting something (GitHub's sudo prompt, an account deletion) gets it filled at most, never sent.
4. **Sign in with Google.** On a site where you use its "Sign in with Google" button, sign in once through it. Next time the picker offers *Continue with Google*: it presses the button and goes through Google's pages with the same Google login (choosing the account, or typing the email, password and code). This is best effort; tell us where it stops.
5. **Search and copy.** The search field is focused as soon as the popup opens, and ↓ moves into the list. The person and copy icons copy the username and password. Copied secrets are cleared from the clipboard after 90 seconds.
6. **Cards and identities.** On a checkout or address form, the popup lists your cards and identities first with a **Fill** button; a card's or identity's own view offers Fill on any page. Check the name, address, email, phone, card number, expiry (boxes and menus) and security code land in the right fields, and that nothing fills on a plain `http://` page for a card.
7. **The item view.** Click a row to see its fields, reveal the password, copy the one-time code and open the website. **Fill only on *host*** makes that login fill only on its exact host, not the rest of its site. **New login** has the same checkbox, ticked: a login saved on `login.example.com` isn't offered on `app.example.com` until it's unticked; `www.` counts as the same host.
8. **The generator.** The wand in the popup makes a password. On a sign-up form, click into the new password field first (or click the mark in it): the popup then opens straight on the generator. **Use on this page** puts the password into the form's new-password fields.
9. **Saving.** After you sign in or sign up somewhere with a login Plaintext doesn't have, the Plaintext button shows a badge. Open the popup to save the login, or to update the password if that username is already saved for the site. A password-only step or a change-password form with no username updates the site's login if it has exactly one, and offers nothing otherwise. Nothing appears in the page itself, so a site can't see or fake the offer. New logins go to your own default vault and fill only on the host they were saved on.
10. **Adding and editing in the popup.** The **+** in the popup makes a new login, already filled in with the page's address and a generated password. Open a login and click the pencil to edit it. Check that what you change shows in the full view, and the other way round.
11. **Locking.** The lock icon locks right away. Plaintext also locks after the idle time you set in settings (10 minutes by default), and when the browser quits.
12. **Unlocking with a security key.** You need a FIDO2 key with a PIN, such as a YubiKey 5, and Chrome 127 or Firefox 150 or later. In Settings, click **Add a security key** under an account, name the key and type your password. The browser asks for the key's PIN and a touch twice. Then lock, and click **Use my security key** in the popup: a settings tab opens. Click **Use my security key** there, and the PIN and a touch unlock that account. Lock and unlock with it again, then try **Remove**. Each account needs its own key setup, and unlocking several accounts takes a touch each. If the browser never asks for the PIN, or the key gives an error, tell us which key and browser.
13. **Unlocking with Touch ID or Windows Hello.** In Settings, click **Add a passkey** (on Windows, **Add Windows Hello**) under an account and type your password. The browser asks twice, for Touch ID or your Mac's password on a Mac. Then lock, and **Use a passkey** (on Windows, **Use Windows Hello**) in the popup works like the security key above. Tell us your browser, system version and which password manager kept the passkey (iCloud Keychain, Google Password Manager, Windows Hello), or the error you got: this hasn't been tried on a real Mac or PC yet. Remove it afterwards, and check whether the passkey for `plaintext.invalid` also left your password manager.
14. **The full view.** Click the arrow icon in the popup, or right-click the Plaintext button and choose **Open Plaintext**: the whole of Plaintext opens in a tab, the same as the web app at getplaintext.org/app. With no account yet, **Create an account** in the popup opens it too. Try everything there: a new account and its Emergency Kit, items of every kind, attachments, vaults and sharing, Watchtower, import and export, and Settings → your account. It shares the popup's unlock: unlocking either one unlocks both, locking either one (or the idle time) locks both, and reloading or closing the tab locks nothing.

## What it deliberately doesn't do

- **Frames and other sites.** It fills a login inside a frame only when the frame has the page's own address (scheme, host and port), never into another site's or subdomain's frame or a sandboxed one, and it never fills a form that sends the password to a different site than the page. Cards and identities fill into the page or a frame of the page's own origin, so card fields in a payment provider's frame (Stripe, Adyen and the like) don't fill yet: copy the number from the card's view.
- **Hidden fields.** Cards and identities fill only fields you can see (not transparent, clipped, tiny or covered), so a page can't take your phone number through an invisible field. A field further down the page still fills.
- **https logins on http pages.** A login saved for an `https://` site is never offered to the plain `http://` version of that page.
- **Shared vaults.** It never saves new logins into a vault someone shared with you.

## Known gaps in this build

- **Security keys and Touch ID / Windows Hello** have been tried only on emulated authenticators so far, the latter only in Chrome. An older key (FIDO2 from before CTAP 2.1) is accepted here, though the CLI refuses it; see DESIGN.md, "Security keys".
- **Offline.** Unlocking needs the server. Once unlocked, the popup keeps working from this browser's copy when the server is unreachable, but nothing syncs until it's back.
- **On Linux,** check that a copied password is gone from the clipboard after 90 seconds (Wayland included), and that the popup fits at your display scaling.
- **The keyboard shortcut** can be changed at `chrome://extensions/shortcuts`, or in Firefox at `about:addons` → gear → **Manage Extension Shortcuts**.

## A local server to test against

```sh
cargo run -p plaintext-server &        # http://localhost:8080
PLAINTEXT_SEED=http://localhost:8080 cargo test -p plaintext-wasm --test extension seed -- --ignored --nocapture
```

The second command creates `alice` with the password `correct horse battery staple` and a few demo logins, and `bob` with the password `bob's own password`. It prints both Secret Keys. The "Demo shop" login is saved for `http://localhost:8090`; set `PLAINTEXT_SEED_SITE` to use another address.

## Building

```sh
wasm/build.sh extension          # Rust core → extension/pkg (Docker on hosts other than Linux x86_64 and Apple silicon)
python3 extension/package.py 4   # extension/dist: chrome/, firefox/, the .zip and the unsigned .xpi (version 0.1.0.4)
```

You can load `extension/dist/chrome` unpacked in Chrome, and `extension/dist/firefox` (or the `.xpi`) as a temporary add-on in Firefox.

## Automated tests

- **CI:** `cargo test` covers the Rust bridge natively. CI also builds the WebAssembly, runs it under Node against a real server through the extension's own `fetch` code (`wasm/tests/extension.rs`), packages both builds and lints the Firefox one with `web-ext lint`.
- **Browsers:** `extension/test/browsers/run.sh` drives both browsers against a fresh local server. In the full view (`full.mjs` in Chrome with Playwright, `full-firefox.mjs` in Firefox), it signs up, goes through every screen, adds and edits a login in the popup and in the full view and checks each sees the other's change, fills it, locks and unlocks from each side, and checks that reloading or closing the full view locks nothing and that deleting the account there leaves the popup with none. It signs in, fills, refuses off-site forms and a login framed by another site or in a sandboxed frame, fills a login framed by its own site, fills an identity and a card on a checkout page (never into transparent, faded, filtered, masked, off-page, tiny, clipped, covered or hidden fields, nor ones with see-through text, under their own opaque label or in a panel with a fading edge, but into a visible phone field, one under a see-through floating label and one under a small opaque one, and never the card's PIN), an identity kept on one multi-line Address field, and a card into a frame of the page's own origin but not another origin's, nor a frame of its own the page fades, clips, moves off the page, shrinks to a speck, scales down or covers, nor fields below a frame's view, fills one-time codes (on a code step, with the password, and in a field named for a code, but never into a postcode, a card's security code, a promo code, boxes of one digit each, a form posting elsewhere or another site's page, and with the login just filled in that tab first), opens the generator from a sign-up form's password field and fills it, saves the new login from the popup, locks and unlocks, then unlocks a second account that has another password. On an emulated security key, it adds the key, unlocks with it twice around a lock, and in Chrome also renews an ended key session with the password, refuses a kept key answer once another tab has renewed the session, refuses another key's output, offers the key again in a tab left open across a lock, checks that a locked account's own key button opens a tab for that account only, which unlocks it and leaves another account on the same key locked, and removes the key, warning first only when that locks the account. In Chrome it then adds a synced passkey on an emulated platform authenticator, checks that a passkey kept after a wrong password is deleted when the tab is left or the list redrawn, that each key is stored with its kind and transports and unlocking passes them on with the right hint, unlocks with it alone and next to a security key, removes it (which deletes the passkey from the authenticator), and refuses a platform authenticator without PRF as the passkey is made. Then it runs the Safari build's scripts in Chrome against a stand-in for the Plaintext app (`safari.mjs` and `fake-app.mjs`), fills a code through them, and copies a password through the app's own copy (this Mac only, hidden from clipboard managers) and never `navigator.clipboard`, unless the app is too old to copy; Safari itself can't be driven unattended. It writes screenshots as it goes. It needs `npm ci --prefix extension/test/browsers`, a Chrome for Testing binary in `CHROME_PATH` and Firefox in `FIREFOX_PATH`.

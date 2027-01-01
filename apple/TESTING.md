# Testing the iPhone, iPad and Mac app

These are development builds, not TestFlight. They run only on the team's registered devices: Nikita's iPhone and the build Mac. Any other device has to be added under Certificates, Identifiers & Profiles → Devices first, and then you build again.

## Build

```sh
apple/release.sh
```

It needs rustup, Xcode and the App Store Connect API key in `~/.appstoreconnect/private_keys/`. The script builds the Rust library, archives the Release app for iOS and for the Mac, and has Apple's cloud sign both archives for development. The build number is the commit count of the checkout, so each new build from main gets a higher one. The results go to `apple/build/release/ios/Plaintext.ipa` and `apple/build/release/mac/Plaintext.app`, with the Mac app also zipped as `apple/build/release/mac/Plaintext.zip` to send to another Mac.

`apple/release.sh --upload`, run from main, also sends both builds to App Store Connect for TestFlight. Don't run it until Nikita says the apps can go there.

## Install

- **iPhone or iPad:** connect it with a cable (Developer Mode must be on), then run `xcrun devicectl device install app --device <UDID> apple/build/release/ios/Plaintext.ipa`. `xcrun devicectl list devices` shows the UDID. The app needs iOS or iPadOS 16 or later.
- **Mac:** quit Plaintext if it's running, replace `/Applications/Plaintext.app` with the new `Plaintext.app` and open it. The Mac version needs macOS 14 or later. On another registered Mac, unzip `Plaintext.zip` and move `Plaintext.app` to Applications. macOS blocks that downloaded copy the first time: allow it under System Settings → Privacy & Security → Open Anyway.

## Server

Use `https://vault.getplaintext.org`. The first account on it needs the setup code, which is in Vaultwarden under "Plaintext: vault.getplaintext.org setup code". After the first account exists, everyone else joins with an invite from someone who already has an account.

To test against a local server instead, run `PLAINTEXT_ADDR=127.0.0.1:7982 PLAINTEXT_URL=http://127.0.0.1:7982 PLAINTEXT_DB=/tmp/pt.db cargo run -p plaintext-server`; its first account needs no code and becomes the admin. The Mac reaches it at `http://127.0.0.1:7982`. A phone needs the Mac's LAN address in `PLAINTEXT_ADDR` and `PLAINTEXT_URL` instead.

## Buying a plan

The App Store sells `com.borodutch.plaintext.cloud.monthly` and `.yearly` (subscription group "Plaintext Cloud" on the App Store Connect app 6840159660), and the server lists them (`PLAINTEXT_APPLE_PRODUCTS`). During a trial Settings → your account shows "Subscribe for … a month / a year" and *Restore Purchases*. Development builds and TestFlight buy in the sandbox, which is free: on vault.getplaintext.org it ties the subscription without paying for a plan, and only a server with `PLAINTEXT_STORE_TESTS=1` (never vault.getplaintext.org) turns it into one. Until that sandbox subscription stops renewing, the account is offered nothing more. App Review buys in the sandbox too, so its demo account needs a trial that hasn't run out: after the purchase its plan stays a trial, with *Manage subscription* in place of the Subscribe buttons. Sign in to a sandbox account under Settings → Developer (iOS) or App Store → Settings (Mac). On the US storefront the Stripe link shows next to them.

## Store screenshots

- **iPhone and iPad:** `STORE=1 apple/autofill.sh <simulator> <dir>` on an iPhone 6.9" and a 13" iPad simulator. The plan shot is also the subscriptions' App Review screenshot. On an iPhone Duo simulator add `HINGE=<duo-hinge>` (below): the cover display's shots come out as usual, and `inner-1.png` (Watchtower) and `inner-2.png` (an item) are the inner display's, 2853×2007. App Store Connect takes both sizes in the `APP_IPHONE_DUO` set. `xcrun simctl status_bar <sim> override --time 9:41` first.
- **Another language:** `STORE=1 SHOT_LANG=de apple/autofill.sh <simulator> <dir>` takes first run, the items, an item, Watchtower, Settings and the account in that language, to check long German or Russian text and right-to-left Arabic. `SHOT_LANG=ar apple/mac-store-shots.sh <dir>` does the same for the Mac shots.
- **The listing in every language:** `STORE=1 STORE_LANGS="ar de …" apple/autofill.sh <simulator> <dir>` signs in once, then for each language gives the demo items its names (`tools/store/demo.json`) and takes the listing's three shots in it (with `HINGE`, the Duo's two inner ones too), about a minute and a half a language. `SHOT_LANGS="ar de …" apple/mac-store-shots.sh <dir>` does the same on the Mac. `python3 tools/store/shots.py ios <dir> [ipad-13|duo]` (or `mac <dir>`) then files them under `appstore/screenshots/<locale>/`, where `tools/store/listings.py` sends them from (tools/store/README.md).
- **Mac:** after `apple/build-rust.sh`, `apple/mac-store-shots.sh <dir>` takes 01-items, 02-shared-vault and 03-watchtower at 1440×900 (2880×1800 on a Retina display), sizes the Mac App Store takes. The Debug app signs in to a local demo account (`PT_SIGNIN`, ShotDriver.swift) and its real window shows on screen for about half a minute, in the system's light or dark appearance.

## Mac unit tests

On a Mac with the store's Plaintext installed, run them unsandboxed, so the Debug test app keeps out of the installed app's container (CI runs them in a VM, sandboxed):

```sh
PROFILE=dev TARGETS=aarch64-apple-darwin sh apple/build-rust.sh
xcodebuild -project apple/Plaintext.xcodeproj -scheme Plaintext -destination 'platform=macOS,arch=arm64' CODE_SIGN_ENTITLEMENTS= test
```

Unsandboxed, `BridgeTests.testThroughTheHost` also runs the real `plaintext-native-host` against the app's socket.

## Timings

How long the Mac's window stops answering while the search is typed, on an account with many items (#1813: with 1,400, a key should stop it for no more than ~30 ms). Import a CSV of ~1,400 logins into an account on a local server (`plaintext import csv`), then sign the Debug app in to it as `mac-store-shots.sh` does, with `PT_TIME` naming searches to type:

```sh
open -n --stderr timings.log --env "PT_SIGNIN=$server	$secret_key	$password" --env "PT_TIME=router,willow ri" \
  .../Build/Products/Debug/Plaintext.app
```

Each search is typed a letter at a time and taken back, three times, then the lists are reloaded and items opened, ~300 ms apart. `PT_TIME` lines give, for each, the worst main-thread stall and the main thread's CPU time in ms. Build it optimized (`SWIFT_OPTIMIZATION_LEVEL=-O`). On a shared, busy Mac the stalls vary run to run; the CPU times vary less, and comparing two builds in turn is fairer than one run.

## What to check

- **First run:** pick the server, create an account, save the Emergency Kit, then turn on Face ID or Touch ID. Sign in on a second device with the Secret Key, or scan the code from Settings → your account → Add a device.
- **Unlock and lock:** Face ID or Touch ID, the password fallback, and auto-lock.
- **Items:** search, favorites, reveal, copy, one-time codes, attachments, and adding and editing every kind of item with the generator. Under *New item*'s kinds: *New template*, an item from it, then *Edit* and *Delete* in the template's menu (the item stays). *Save as template* in an item's menu has its fields without their values.
- **Sharing, Inbox, Agents, Watchtower and Import**, plus more than one account.
- **Accounts** (each over its vaults in the sidebar or the vault menu, with *New vault* and *People*, a locked one with *Unlock*): `ACCOUNTS=1 apple/autofill.sh <simulator> <dir>`, on an iPhone and an iPad.
- **People** (under the account in the sidebar or the vault menu, Settings → your account → People, or People beside the account's vaults under Vaults and sharing, on a local server started with `PLAINTEXT_TEAMS=1 PLAINTEXT_SIGNUP=open`; the team part is hidden on a server without teams). `PEOPLE=1 apple/autofill.sh <simulator> <dir>` drives most of it; by hand:
  - make a team;
  - fake its payment with `UPDATE teams SET until=<now+30 days>, seats=3; UPDATE team_members SET covered_since=<now>;` in the server's database;
  - invite a second account: the invite shows in its Inbox and counts in the badge. Decline it there, invite again and join, then leave;
  - make an invite link: it shows under *Invited*, or in the list without a team, until it's used. Copy it, then take it back;
  - as the owner, verify a member, change the seats, hand over and delete the team;
  - remove a member who is in a vault you own: they're out of the vault too, with a new key;
  - outside the US storefront there's no *Pay for N seats*, *Manage subscription*, *Add a seat and invite* or price, and no *Seats* once your own card pays for the team.
- **iPhone Duo and iPad windows:** the layout follows the window's size classes. A folded Duo (the cover display) and an iPad window at compact width (Slide Over, a third of Split View) show the phone's tabs, which iOS draws as a rail beside the cover display; the Duo's inner display and full iPad windows show the sidebar and columns. Fold and unfold with an item open, with the editor holding typed text, and in Watchtower: each stays. `FOLD=1 HINGE=<duo-hinge> apple/autofill.sh <Duo simulator> <dir>` checks that with real folds and keeps the inner display's screenshots (`inner-N.png`; build `duo-hinge` from github.com/tosbaha/duo-fold-control, `tools/duo-hinge.m`). Without `HINGE`, on any iPhone simulator, the Debug app takes turning it sideways for unfolding (`-foldOnTurn`).
- **The iPad's sidebar:** `SIDEBAR=1 apple/autofill.sh <simulator> <dir>` on an iPad leaves Settings, with a page of it open, for each row of the sidebar, both ways up. With `HINGE` (above) it does that on an unfolded Duo, then folds and unfolds with Settings open.
- **Mac, in a real window:**
  - the three-column layout and the menus;
  - the shortcuts: ⌘N new item, ⌘F find, ⌘C copy password, ⇧⌘C copy username, ⌥⌘C copy the one-time code, ⌘E edit, ⌘S save in the editor and ⌃⌘L lock;
  - unlocking with Touch ID.
- **Mac, opening a newer version over an older one** (two builds of `VERSION=… apple/release.sh --direct`; Debug builds never ask), in a VM, since they share the installed app's data:
  - with the older one in Applications running, its window open or closed: open the newer one from another folder, then replace the one in Applications and open it. Each asks *Restart Plaintext to update?*; *Restart* leaves only the newer one running, *Not now* only the older one, in front;
  - with the editor open in the older one, *Restart* leaves it there and the question says why; right after a Save, with the server stopped or slow, the older one still quits once it is saved, and a second *Restart* meanwhile (or during an import) loses nothing;
  - with 0.1.17 or earlier running, it asks to quit that one, and opens by itself once it's gone;
  - open the same version from another folder: the running one comes forward.
- **Mac Quick Access and the menu bar** (Settings → Quick Access):
  - in another app press ⇧⌘Space (or the menu bar icon → Quick Access): the search opens over that app, which stays in front. Type to search, ↑↓ to pick, ⌘C, ⇧⌘C and ⌥⌘C copy, ⌘O opens the item, Escape or a click elsewhere closes it;
  - Return in a login form types the username, Tab and password, and ⌘Return the one-time code, without pressing Return there. The first time, macOS asks for Accessibility access and nothing is typed; after allowing Plaintext under System Settings → Privacy & Security → Accessibility, Return types. Opened over Plaintext itself, Return copies the password;
  - locked, it asks Touch ID or offers the main window; a lock while it's open closes it;
  - closing the main window leaves Plaintext unlocked in the menu bar (Open Plaintext brings the window back), *Lock when the window closes* locks then, and with *Keep running in the background* off the icon goes and closing the window quits;
  - pick ⌃⇧Space or None, and a shortcut another app holds says so under the section.
  - `PT_QUICK=<query>` with the `mac-store-shots.sh` sign-in (`PT_SIGNIN`) opens Quick Access searching for it after the store shots, then over the locked app, and logs `PT_SIGNIN quick` and `quick-locked` for a capture of the panel (window layer 3). While the store's Plaintext runs, build the Debug app with another `PRODUCT_BUNDLE_IDENTIFIER`, or it opens no window.
- **Locations and Nearby:** `NEARBY=1 apple/autofill.sh <simulator> <dir>` checks Nearby at an item's place, somewhere else and refused, puts the current location on an item and picks its place on the map. It gives a debug build the position as `PT_LOCATION="lat,lon"` (or `denied`), so the system isn't asked. To see its question, launch without that and set *Features → Location* in the Simulator. On a Mac, answer it once, then turn Plaintext off in System Settings → Privacy & Security → Location Services and press *Look again*.
- **Categories, folding and reused passwords:** `FOLDS=1 apple/autofill.sh <simulator> <dir>` on an iPhone narrows the list with the categories over it, with a search typed; on an iPad it folds an account's vaults and the tags away in the sidebar. On both it picks a suggested tag in the editor, and goes from an item's reused password to its list in Watchtower. On the Mac, ← and → fold and unfold the account selected in the sidebar.
- **Notes and Wi-Fi codes:** `NOTES=1 apple/autofill.sh <simulator> <dir>` reads a Wi-Fi item's QR code off the screen, checks its notes show their Markdown and opens a link in them. On the Mac, select text in a note with a link in it, and click the link.
- **Related items and item links:** `RELATED=1 apple/autofill.sh <simulator> <dir>` links two items, opens one from the other, copies an item link and opens it from outside the app: over an editor, locked, malformed and for an item that isn't there. On the Mac, `open -a <the built Plaintext.app> "plaintext://item/…"` shows the item in the window that's open, not a second one. A Debug build stays registered for `plaintext://` until `lsregister -u <the built Plaintext.app>`.
- **One-time code links:** `CODES=1 apple/autofill.sh <simulator> <dir>` picks Plaintext in Settings → General → AutoFill & Passwords → *Set Up Codes In*, then opens `otpauth://` links: over the list, a sheet and an editor with changes, into a login, into one with another code or the same one, as a new login, ones no code comes from, and locked. On the Mac, `open -a <the built Plaintext.app> "otpauth://totp/…"`; System Settings has the same *Set Up Codes In*, with Passwords picked until you change it.
- **iOS 16** (iPhone 8, 8 Plus and X, iPad 5th generation and later): AutoFill has passwords only, an item's passkeys and Settings → AutoFill say passkeys need iOS 17, and an earlier version opens in a sheet. SwiftUI there redraws every view of the model on any change (`Tracked.swift`), so look for a screen that hangs. Its simulator runs only on macOS 26 and earlier, and Xcode 27's UI test runner needs iOS 17, so `autofill.sh` can't test it: go through it by hand.
- **AutoFill and passkeys:** turn on Face ID or Touch ID unlock, then "Use Plaintext for AutoFill" in Plaintext's Settings → AutoFill. It asks the system to switch Plaintext on (iOS 18 and macOS 15) or opens the system settings (Settings → Passwords → Password Options on iOS 17, where iOS 16 has it too and the app says so instead of a button, and System Settings → Passwords → Password Options on macOS 14). Then:
  - on the iPhone, fill a login in Safari and in another app from the keyboard's Passwords button or the QuickType bar; on the Mac, from the suggestions under a login field;
  - save a passkey on a WebAuthn test site such as webauthn.io and sign in with it;
  - on iOS 18 and later, choose AutoFill → Passwords → Plaintext in a text field's menu, pick a card and its number: it goes into the field (`INSERT=1 apple/autofill.sh` does it on a simulator);
  - on iOS 26.2 and later, sign up on a site with a new password, choose Plaintext when iOS asks where to save it, then Save in Plaintext's sheet: the login is in the app (`SAVE=1 apple/autofill.sh` signs up on a local page and checks the server has it). Sign in again with a changed password: the sheet offers to update the saved one;
  - sign in with a passkey imported from an unencrypted Bitwarden JSON export;
  - on iOS 18 or macOS 15 and later, give a login a one-time code, then open a page of its site with a code field (`autocomplete="one-time-code"`): the QuickType bar (on the Mac, the suggestions under the field) offers the code from Plaintext and fills it after Face ID or Touch ID. The simulator never asks a provider for codes, so only a device can check this.
- **Chrome, Firefox, Edge or Brave on the Mac, and the CLI** (a build signed by `apple/release.sh` or the store, from a checkout where host/ connects to the Mac app's group socket and the extension offers the app on the Mac, #1458; Debug builds don't take the installed app's place):
  - in the app's Settings → Browsers and the CLI choose Connect Browsers…, then Connect on Application Support in the Open panel (another folder shows an error): it writes the manifests into each browser's `NativeMessagingHosts` folder under `~/Library/Application Support` (Firefox's under `Mozilla/`), pointing at `Plaintext.app/Contents/MacOS/plaintext-native-host`. The app can't write there by itself: App Review refused the temporary exception that did (2.4.5(i));
  - in the extension's settings choose "Use the Plaintext app", check that both sides show the same code and choose Pair in the app's window, then fill a login after Touch ID;
  - with Plaintext locked and the cursor in a page's password field, choose Unlock Plaintext in the list under it: the system's prompt comes up in front with the keyboard, whether Plaintext's window was behind the browser, minimized, closed, or the app wasn't running. Cancel and go back to the browser: within a few seconds the list says to unlock Plaintext, and Unlock works again;
  - `plaintext pair`, then `plaintext unlock`: Touch ID names the CLI, and `plaintext ls` works without the password. Settings → Browsers and the CLI lists both, and Remove cuts each off;
  - with Auto-lock set to Immediately and Touch ID on, `plaintext unlock` and an `ssh` through the agent, each with Plaintext locked: both work, and Plaintext is locked again once it's behind another app;
  - the first time, check macOS doesn't ask Terminal or the browser for access to another app's data (the host and the CLI reach the app's group container).
- **Safari on the Mac:** open the Mac app once, turn on the Plaintext extension under Safari → Settings → Extensions and allow it on the site when Safari asks. Then open its toolbar button on a login page and fill. It uses the same Touch ID unlock. On a login page the account picker opens over the field (or in the page's top right corner), a pick signs in, and with *Sign in automatically* on (Settings → Signing in on websites, in the Mac app) a page with one login signs in as it opens, and with several the picker asks; locked, the page's corner asks to sign in with Plaintext, and Unlock asks for Touch ID and then signs in. On a checkout page the popup offers your cards and identities and fills them (never a card's PIN, and a card only into an https page).

The extensions' App IDs need the `group.com.borodutch.plaintext` App Group in the developer account (Certificates, Identifiers & Profiles → Identifiers → `com.borodutch.plaintext.autofill` and `com.borodutch.plaintext.safari` → App Groups). The API key can't assign it, so without it the export fails with "doesn't support the group.com.borodutch.plaintext App Group".

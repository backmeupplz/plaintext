# Testing the Android app

## Build

You need the Android SDK (`ANDROID_HOME`, with NDK 28.2.13676358), JDK 17, rustup and `cargo install cargo-ndk --version 4.1.2`. Then, from the repo root:

```sh
android/build.sh                                   # release APK, arm64-v8a + x86_64
ABIS=arm64-v8a PROFILE=dev TASK=assembleDebug android/build.sh   # quick debug build (x86_64 for an Intel emulator)
```

The script builds `plaintext-ffi` with cargo-ndk, generates the Kotlin bindings with UniFFI and runs Gradle. The APKs end up in `android/app/build/outputs/apk/`. A release build is signed only when `android/keystore.properties` exists. The keystore lives in Vaultwarden under "Plaintext: Android release keystore" and never goes into the repo.

## Install

```sh
adb install -r android/app/build/outputs/apk/release/app-release.apk
```

The debug build installs next to it as `com.borodutch.plaintext.debug`. Debug builds allow screenshots. Release builds set FLAG_SECURE, so the app shows up black in screenshots, recordings and the recents view.

## A local server

```sh
PLAINTEXT_URL=http://10.0.2.2:7982,http://127.0.0.1:7982 PLAINTEXT_ADDR=127.0.0.1:7982 PLAINTEXT_DB=/tmp/pt.db cargo run -p plaintext-server
```

The emulator reaches it at `http://10.0.2.2:7982`, and the CLI on the Mac at `http://127.0.0.1:7982`. Sign-in works only at the addresses `PLAINTEXT_URL` lists. The app allows plain http only for local and private addresses, and it says so on screen. The first account needs no code and becomes the admin. Use the CLI (`PLAINTEXT_HOME=/tmp/bob PLAINTEXT_KEYCHAIN=file plaintext signup …`) for the people you share with.

## What to check

- **First run:** pick a server, create an account, save the Emergency Kit as a PDF (or print it), then turn on biometric unlock (fingerprint or face). Sign in on a second device by typing the Secret Key, by scanning the code from Settings → your account → Add a device, or with *Show a code to scan*, which a signed-in device scans under Add a device → *Scan a code on the new device* (the web app answers one too); then only the password is left. Fold, unfold and rotate while the code shows: it stays the same code.
- **Unlock:** one fingerprint or face check opens every account. "Use password" is the fallback. Enrolling a new fingerprint asks for the password once. The app locks when the screen turns off (also while it's in the background long enough for Android to cache it: `adb shell dumpsys activity processes | grep plaintext` shows `cch`), after the idle time set in Settings → Security, and right away if Auto-lock is set to Immediately. *Sign in with your Emergency Kit* on the lock screen with a new account: it doesn't open with the fingerprint (`adb shell run-as com.borodutch.plaintext.debug cat shared_prefs/plaintext.xml` has no `session2.` entry for its id), Settings → Security, the link page and the breach check can't change, and the other accounts that open with the fingerprint can't be signed out, until one of them is unlocked alongside it (Settings → that account → password).
- **Items:** search, favorites, the vault picker and swipe actions. On an item: reveal, copy (the copy is marked sensitive and cleared after the set time, and on lock), large type, the one-time code countdown and attachments. Add and edit every kind, with the generator.
- **Sharing:** a vault's owner sees *Activity* on its screen (who read it, saved or deleted items and changed its members, newest first). Share a vault, verify someone by comparing fingerprints or scanning their code, send an item to someone's inbox, or create a share link.
- **Leaving a vault:** Leave vault at the bottom of a vault's screen (not on the default vault). When a sync names a vault that counts against your storage (someone made you an owner and left, with `PLAINTEXT_QUOTA_MB` set on the server), the banner and Settings → Vaults and sharing offer Leave…. The confirmation warns as the CLI does.
- **Tablets and foldables:** at 600 dp wide and up (a tablet, an unfolded foldable, a phone on its side) the tabs move to a rail and items and settings pages open beside the list; the editor is a dialog. Start editing an item, then rotate, fold and unfold: the open item and what you typed stay. One emulator covers the sizes: a `pixel_fold` AVD folds with `adb emu fold` / `adb emu unfold`, and `adb shell wm size 1920x1080` + `wm density 320` (7" landscape) or `wm size 2560x1600` (10") stand in for tablets (`wm size reset` and `wm density reset` after).
- **Team** (a server started with `PLAINTEXT_TEAMS=1`; without it Settings → your account shows no Team row): *Make a team*, then fake its payment in the server's database (`UPDATE teams SET until=<now+30 days>, seats=3; UPDATE team_members SET covered_since=<now>;`) and invite a second account made with the CLI. The CLI (`plaintext team …`) joins, and the owner's screen lists the member with *Verify* and *Remove*. *Remove* someone in a vault you own: *Also remove them from …* (on) takes them out of it with a new key. Check *Join*/*Decline* from the invited side, *Leave team*, *Seats*, *Hand over*, *Team vault* (opens the Share sheet) and *Delete team*. A downloaded or `adb install`ed APK shows *Pay for N seats* and the price; a Play-installed build shows neither, and no *Seats* once the owner's own subscription pays. Rotate and fold with a dialog open: it stays, with what you typed.
- **Inbox, Agents, Watchtower, Import** (1PUX, Bitwarden JSON, CSV, a Credential Exchange JSON file (`plaintext import cxf` reads the same), and Import from another app, which needs a password manager on the phone that offers Credential Exchange export), plus several accounts on one or more servers.
- **Security keys for signing in** (needs a real FIDO2 key; the emulator has no NFC and doesn't pass USB keys through): Settings → the account → *Add a security key*, type the password (and the key's PIN if it has one), Continue, then hold the key to the back of the phone (or plug it in and touch it twice). The recovery codes show once and the key is listed. On another phone, signing in now asks for the key: holding it to the phone (or plugging it in and touching it) signs in, and the next sign-in there doesn't ask; *Approve on my server's page instead* still works, but isn't remembered. A key that wants its PIN for every use asks for it, then for another tap; another account's key says it isn't one this account signs in with. *New recovery codes* (with the password) shows ten new ones once. *Refuse sign-ins approved on the server's page* (with the password) turns direct-only on; a sign-in on another phone then offers the key or a recovery code, not the page, and the page refuses. From a session the page approved, both changes show the server's refusal. *Remove* (with the password) on the last key turns the requirement off. Without a PIN typed on a key that has one, it says so; a wrong PIN or password returns to the form.

- **Autofill:** Settings → Autofill picks Plaintext as the phone's Autofill service. Firefox and its forks fill natively. Chrome, Vanadium and other Chromium browsers fill only once Settings → Autofill services → Autofill using another service is on (Chrome 131 and later), and Chrome autofills only https pages. Browsers that reach Autofill only through compatibility mode (older Chromium forks without that setting) get nothing, since Plaintext doesn't declare it. Locked, a login field offers only *Unlock Plaintext*; unlocked, it lists the logins saved for the site or app and *Search Plaintext*. A one-time code field (`autocomplete="one-time-code"` on a 2FA page) lists only the logins there with a one-time code and fills the current code. Submitting a new login offers to save it, which opens the editor; a new password for a saved login opens that login. Picking a login saved for another site asks first and can remember the app for it.

- **Passkeys (Android 14 and later):** Settings → Passkeys opens the system's Passwords, passkeys and accounts screen; turn Plaintext on there (on an emulator, `adb shell settings get secure credential_service` then lists `…/com.borodutch.plaintext.PlaintextCredentials`). In Chrome, open https://webauthn.io, type a username and tap Register: the system's sheet offers *Create passkey … Plaintext*, which unlocks Plaintext if needed and saves the passkey in a new login for webauthn.io (or the login with that username). Tap Authenticate: the sheet offers it (under Sign-in options when another provider comes first), and the page says *You're logged in!*. With Plaintext locked (force-stop it), the sheet offers *Unlock Plaintext* first. Register the same username again: Plaintext says it already has one and the page says the authenticator was previously registered. An app's passkeys need its site's `assetlinks.json` to name the app with `delegate_permission/common.get_login_creds`; apps that ask Credential Manager for a password get the logins saved for them.

On a busy machine the emulator's Chrome may draw pages black (or the emulator hang while it starts its GPU). The page still works underneath: `adb shell am set-debug-app --persistent com.android.chrome`, `adb forward tcp:9222 localabstract:chrome_devtools_remote`, and read it through `http://localhost:9222/json` with the DevTools protocol. `adb shell 'echo "_ --disable-fre --no-first-run" > /data/local/tmp/chrome-command-line'` skips Chrome's first-run screens (`--disable-gpu` crashes it).

## Buying a plan

Google Play's billing only runs in a build Google Play installed: the internal testing track of the Play Console app "Plaintext Passwords" (com.borodutch.plaintext; testers are the account's license testers). A downloaded or `adb install`ed APK offers Stripe's checkout instead. The server lists the products (`PLAINTEXT_PLAY_PRODUCTS=cloud`, base plans `monthly` and `yearly`); during a trial Settings → your account shows "Subscribe for … a month / a year". A license tester's purchase is free: on vault.getplaintext.org it ties the subscription without paying for a plan, and only a server with `PLAINTEXT_STORE_TESTS=1` (never vault.getplaintext.org) turns it into one. After paying, the plan turns into Personal and *Manage subscription* opens Google Play's subscriptions page.

## Emulator tips

`adb emu finger touch 1` acts as a fingerprint once one is enrolled (Settings → Security → Fingerprint). Biometric unlock needs a screen lock PIN.

# Testing the iPhone, iPad and Mac app

These are development builds, not TestFlight. They run only on the team's registered devices: Nikita's iPhone and the build Mac. Any other device has to be added under Certificates, Identifiers & Profiles → Devices first, and then you build again.

## Build

```sh
apple/release.sh
```

It needs rustup, Xcode and the App Store Connect API key in `~/.appstoreconnect/private_keys/`. The script builds the Rust library, archives the Release app for iOS and for the Mac, and has Apple's cloud sign both archives for development. The build number is the commit count of the checkout, so each new build from main gets a higher one. The results go to `apple/build/release/ios/Plaintext.ipa` and `apple/build/release/mac/Plaintext.app`, with the Mac app also zipped as `apple/build/release/mac/Plaintext.zip` to send to another Mac.

`apple/release.sh --upload`, run from main, also sends both builds to App Store Connect for TestFlight. Don't run it until Nikita says the apps can go there.

## Install

- **iPhone or iPad:** connect it with a cable (Developer Mode must be on), then run `xcrun devicectl device install app --device <UDID> apple/build/release/ios/Plaintext.ipa`. `xcrun devicectl list devices` shows the UDID. The app needs iOS or iPadOS 17 or later.
- **Mac:** quit Plaintext if it's running, replace `/Applications/Plaintext.app` with the new `Plaintext.app` and open it. The Mac version needs macOS 14 or later. On another registered Mac, unzip `Plaintext.zip` and move `Plaintext.app` to Applications. macOS blocks that downloaded copy the first time: allow it under System Settings → Privacy & Security → Open Anyway.

## Server

Use `https://vault.getplaintext.org`. The first account on it needs the setup code, which is in Vaultwarden under "Plaintext: vault.getplaintext.org setup code". After the first account exists, everyone else joins with an invite from someone who already has an account.

To test against a local server instead, run `PLAINTEXT_ADDR=127.0.0.1:7982 PLAINTEXT_URL=http://127.0.0.1:7982 PLAINTEXT_DB=/tmp/pt.db PLAINTEXT_SETUP_CODE=setup cargo run -p plaintext-server`. The Mac reaches it at `http://127.0.0.1:7982`. A phone needs the Mac's LAN address in `PLAINTEXT_ADDR` and `PLAINTEXT_URL` instead.

## What to check

- **First run:** pick the server, create an account, save the Emergency Kit, then turn on Face ID or Touch ID. Sign in on a second device with the Secret Key, or scan the code from Settings → your account → Add a device.
- **Unlock and lock:** Face ID or Touch ID, the password fallback, and auto-lock.
- **Items:** search, favorites, reveal, copy, one-time codes, attachments, and adding and editing every kind of item with the generator.
- **Sharing, Inbox, Agents, Watchtower and Import**, plus more than one account.
- **Mac, in a real window:**
  - the three-column layout and the menus;
  - the shortcuts: ⌘N new item, ⌘F find, ⌘C copy password, ⇧⌘C copy username, ⌥⌘C copy the one-time code, ⌘E edit, ⌘S save in the editor and ⌃⌘L lock;
  - unlocking with Touch ID.

AutoFill, passkeys and the Safari extension aren't in this build. They come later.

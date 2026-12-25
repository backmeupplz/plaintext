# The Windows app in the Microsoft Store

Everything a Partner Center submission asks for, except what only exists once the account does. The Store signs
the package itself, which is how Windows builds get a trusted signature (#1318).

The Store has had the app since 2026-12-24, first as 0.1.17.0. It runs on x64 PCs, and
`winget install --source msstore 9NRSHDRP3R65` installs it too. The app isn't in winget's community repository, where
releases submit only the command line (packaging/winget).

## The app in Partner Center

The Partner Center account is Borodutch Labs' company account (publisher Borodutch Labs). The name
Plaintext was taken, so the app is **Plaintext Passwords**, reserved on 2026-12-16:

| | |
| --- | --- |
| Store ID | 9NRSHDRP3R65, https://apps.microsoft.com/detail/9NRSHDRP3R65 |
| Package/Identity/Name | `BorodutchLabs.PlaintextPasswords` |
| Package/Identity/Publisher | `CN=0309E2C7-78C9-4669-A1C6-F6B3ADA0E3EA` |
| Package/Properties/DisplayName | `Plaintext Passwords` |
| Package/Properties/PublisherDisplayName | `Borodutch Labs` |
| Package family name | `BorodutchLabs.PlaintextPasswords_w7hmb7z1pensp` |

The package is built on a Windows PC as windows/README.md describes:

    powershell -ExecutionPolicy Bypass -File windows\build.ps1 -StoreName BorodutchLabs.PlaintextPasswords -StorePublisher "CN=0309E2C7-78C9-4669-A1C6-F6B3ADA0E3EA" -StorePublisherName "Borodutch Labs" -StoreDisplayName "Plaintext Passwords"

That writes `windows/dist/plaintext-windows-x64-store.msix`, unsigned, as version `<Plaintext.csproj Version>.0`.
Each submission needs a higher version than the last, so the Store follows the releases. A release after 0.1.17
(the app has to know this build) can also be repacked as it is: unzip `plaintext-windows-<version>.zip`, run the script
`build.ps1` uses on its folder, and pack that with the SDK's `makeappx`:

    powershell -ExecutionPolicy Bypass -File windows\store\manifest.ps1 Plaintext BorodutchLabs.PlaintextPasswords "CN=0309E2C7-78C9-4669-A1C6-F6B3ADA0E3EA" "Borodutch Labs" "Plaintext Passwords"
    makeappx pack /h SHA256 /d Plaintext /p plaintext-store.msix

`manifest.ps1` sets the identity, names and version, and takes out the `unvirtualizedResources` capability and the
virtualization elements that come with it.

## What the Store build can't do

Microsoft refused `unvirtualizedResources` under policy 10.6.3 twice: Submission 1 (0.1.11) on 2026-12-23, and 0.1.13
with narrower lists and a longer justification on 2026-12-24 ("You may want to remove the restricted capability and
resubmit"). So the Store build goes without it, and Windows keeps what it writes to HKCU and AppData inside its
package. The app knows it's this build by its own manifest (`Native.StoreBuild`). The test MSIX and the portable zip
keep the capability and work as before.

- **It doesn't connect to the browser extension.** Chrome, Edge and Firefox find a native-messaging host only in the
  real HKCU. The app registers none, Settings → Browsers and the CLI says so, and Getting started has no browser step.
  The extension works on its own, signed in to the same account. The CLI still pairs, since it talks to the app's pipe.
- **Its data goes when it's uninstalled**, Secret Keys included, so signing in again takes the Emergency Kit or another
  device. It's in `%LOCALAPPDATA%\Packages\BorodutchLabs.PlaintextPasswords_w7hmb7z1pensp\LocalCache\Plaintext` (not in
  LocalState, which Windows backs up to the cloud), so it isn't shared with the portable zip or the test MSIX.
  Updates keep it.
- **Crash reports** can't be turned off through WER's list in HKCU, so the app sets its error mode
  (`SEM_NOGPFAULTERRORBOX`) every two seconds, as something that starts with it sets it back once. On Windows 11
  (26300) an unlocked app then left no report and no dump after unhandled exceptions, access violations, stack
  overflow, heap corruption, `abort` and `Environment.FailFast`, where each left both without it. What stays
  uncovered: a crash in the seconds before the mode is set, mostly right after starting, is still reported, with the
  threads' stacks (`WerSetFlags` asks for no heap); the .NET runtime may still write an exception's type, message and
  stack trace to the Application event log; and nothing here stops a dump someone takes on purpose (Task Manager, a
  debugger).

Checked with an installed, signed package of this build under a test identity on 2026-12-24: opening attachments in
Notepad and Photos and their deletion on lock, saving an attachment, the kit's PDF and an export, an update that kept
the account, Quick Access, Auto-Type, the notification-area icon, a `plaintext://` link, `plaintext pair`, the SSH
agent, and adding Plaintext to Windows' passkey providers and Windows starting it as one.

## Listing

**Name:** Plaintext Passwords. **Category:** Security (subcategory none), or Productivity if Security isn't offered.
**Price:** free (Plaintext Cloud is a subscription sold on the web; self-hosted servers cost nothing).
**Markets:** all. **Privacy policy:** https://getplaintext.org/privacy/. **Website:** https://getplaintext.org.
**Support contact:** support@borodutch.com.

**Short description, description, features and search terms:** `listing/en.md`, and in each of the 21 languages
`listing/<language>.md` (the codes of `i18n/`; `tools/store/check.py` checks them in CI). To put them all into Partner
Center at once, run `python3 tools/store/msstore.py <folder>` and import that folder in the submission (Store
listings → Import listings → Import folder). It fills one column per language of the MSIX manifest, each with that
language's screenshots below, and the English ones in the default column. Partner Center's guidance is to keep URLs
out of the description, and keep lists of platforms and other products out too: the Chrome Web Store rejected one as
keyword spam.

**Screenshots:** 1-items.png, 2-family.png, 3-watchtower.png and 4-generator.png here in English, and the same four
in each language in `shots/<language>/`, 1440×900 (the Store takes 1366×768 or larger). They come from a
`build.ps1 -Screenshots` build (windows/README.md: the PC captures WinUI windows black, so the app saves its own
window) in a dark theme, signed in to a local server with apple/mac-store-shots.sh's demo account. For each language
the app runs with `PLAINTEXT_LANG=<language>`, and the demo items take that language's names first
(`tools/store/demo.py <from> <language> --family`, as mac-store-shots.sh does).

## Age rating (IARC questionnaire)

App type: All other app types. The answers given on 2026-12-16: no ratings-relevant content in the package; users
**can** exchange content (shared vaults, sent items), but it isn't the app's main content, nothing is shared publicly,
there is no blocking, reporting or chat moderation, and sharing is limited to people the person invites; no online
content from elsewhere; no age-restricted products; no location sharing; **yes** to buying digital goods (the
Plaintext Cloud subscription, bought on the web through a link in the app, without loot boxes); no cash rewards; not
a browser or search engine; not news or education. That gave 3+ / Everyone (IARC 3+, PEGI 3, ESRB Everyone, USK 0),
with Brazil at 14 because users interact.

Properties: Security, privacy policy URL as above, account support details, and the declaration that the app takes
payments without the Store's commerce system.

## Submission options

- **Restricted capabilities:** one is left, with a justification of at most 500 characters.
  - `runFullTrust`: "Plaintext Passwords is a WinUI 3 desktop password manager packaged as MSIX, so it runs full
    trust like other packaged desktop apps. It types passwords into other apps with Auto-Type at the user's request,
    shows a notification-area icon with a global shortcut for Quick Access, answers its own command-line tool and
    ssh over named pipes, and is a Windows passkey provider through a COM server. It needs no administrator rights."
- **Device capabilities:** webcam, to scan the Emergency Kit's QR code or another device's when signing in, and
  location, to list the items saved near the person (Nearby) and to save where they are on an item. The position is
  asked for only while either is used, is compared with the items on the PC, and leaves the PC only inside an item the person puts it in and
  saves, end-to-end encrypted.
- **Notes for certification** live on the app's Additional Testing Information page in Partner Center, not in the
  submission: a description of how to sign in (Sign in, Plaintext Cloud, the username, Enter Secret Key, the password,
  then Not now on the Windows Hello prompt) and three credentials, Username, Secret Key and Password. They are the
  extension's reviewer account, `extreview` (extension/store/README.md says where its details are kept), whose trial
  ends on 2026-12-23; after that it can still sign in and show its items, but can't save. The notes tell testers to
  create an account of their own for that. The notes must not explain
  `unvirtualizedResources` any more, as they did for the second submission: the package has no such capability.

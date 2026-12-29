# Plaintext for Windows

A native WinUI 3 app (Windows App SDK, C#/.NET 10) for Windows 10 2004 and later and Windows 11, x64. It runs the
same Rust core as the other apps through the `ffi` crate, with C# bindings from
[uniffi-bindgen-cs](https://github.com/NordSecurity/uniffi-bindgen-cs).

## Install

Get **Plaintext Passwords** on the [Microsoft Store](https://apps.microsoft.com/detail/9NRSHDRP3R65), or run
`winget install --source msstore 9NRSHDRP3R65`. The Store signs that package itself, so Windows shows no warning. Its
data is in its own package and goes when it's uninstalled, Secret Keys included, and it can't connect to the browser
extension ([store/README.md](store/README.md) says why).

For an app that connects to your browsers, install the portable zip with Scoop or Chocolatey:

    scoop bucket add plaintext https://github.com/backmeupplz/scoop-bucket
    scoop install plaintext/plaintext-desktop

    choco install plaintext-desktop

From Scoop, it updates itself from 0.1.29 on: it has Scoop download a new version and says **Restart to update** once that's
ready. Chocolatey's updates with `choco upgrade plaintext-desktop`. An unpacked zip says when a new version is out.

It saves and uses passkeys in the browsers paired with it, through the extension. Windows' own list of passkey managers
takes only the Store version or the MSIX below ([Passkeys](#passkeys)).

## Install a test build

Every release and the `apps-*` prereleases with test builds carry the app in two more forms. Both bring their own .NET
and Windows App SDK, so nothing else needs installing.

- **The MSIX** (`plaintext-windows-….msix`) installs Plaintext like any app, with a Start menu entry, and a newer one
  installs over it. It's signed with a test certificate of our own, not one Windows already knows, so trust that
  certificate once (this needs an administrator):
  1. Download `plaintext-test-builds.cer` from the same release. In its **Details**, the thumbprint must be
     `6784c3f945038a213d8eee0c7d745c803629c070`.
  2. In PowerShell run as administrator, in the download folder:
     `Import-Certificate -FilePath plaintext-test-builds.cer -CertStoreLocation Cert:\LocalMachine\TrustedPeople`.
     (Or open the file, choose **Install Certificate**, **Local Machine**, and place it in **Trusted People**.) Put it
     only there, never in the trusted root authorities.
  3. Open the `.msix` and choose **Install**, or run `Add-AppxPackage <file>.msix`.
- **The portable zip** (`plaintext-windows-….zip`): unzip it anywhere and run `Plaintext.exe`. It isn't signed, so
  SmartScreen says "Windows protected your PC": choose **More info**, then **Run anyway**.

Both use the same data, so you can switch from one to the other, but only one runs at a time. Opening a newer version
while an older one runs asks to restart into it. To Windows they're two
different apps, which may each get a Windows Hello key of their own, so after a switch Plaintext can ask for your
password once to turn unlocking with Windows Hello back on. Uninstalling the MSIX keeps the data.

Your data stays in `%LOCALAPPDATA%\Plaintext`: `plaintext.json` (accounts, settings, and sessions sealed with your
Windows Hello key and then with DPAPI), `data\` (each account's encrypted copy of its vaults, and its website icons, sealed the same way) and, while one is open in another app, `open\`
(an attachment decrypted for it, read-only, deleted when Plaintext locks or starts, and a minute after switching apps
with "lock immediately" set). Plaintext opens only documents, pictures and media that way; save other files instead. Secret Keys are sealed with DPAPI, which opens them only
for your Windows user on this PC. Deleting the folder signs this PC out of every account.

## Quick Access and Auto-Type

Ctrl+Shift+Space in any app, or Plaintext's icon in the notification area, opens Quick Access above that app.
1Password uses the same shortcut, so Settings → Quick Access can change it to Ctrl+Alt+Space or turn it off. Quick
Access searches every unlocked account, and items named in the app's window title come first. Enter types the login's
username, Tab and password into the app (Auto-Type) without pressing Enter, and Ctrl+Enter types its one-time code
(Enter does, for an item with only a code). Ctrl+C copies the password, Ctrl+Shift+C
the username, Ctrl+Alt+C the one-time code, and Ctrl+O opens the item in the main window. While Plaintext is locked, it
asks Windows Hello. Closing the main window leaves Plaintext running in the notification area, still unlocked (unless
Auto-lock is set to Immediately), so the paired browsers and Quick Access keep working until the idle time or Windows
locks; Settings → Quick Access can make closing lock it (**Lock when the window closes**) or quit it. Quit is in the
icon's menu. Windows doesn't let Auto-Type reach an app that runs as administrator.

## The browser extension and the CLI

Plaintext, except the version from the Microsoft Store, registers itself with Chrome, Edge and Firefox each time it starts, so the Plaintext extension can fill from
the app's vaults instead of signing in on its own: in the extension's settings, choose **Use the Plaintext app**, check
that the app shows the same code, and choose **Pair** there. The extension then unlocks with Windows Hello through the
app and stays unlocked until Plaintext locks; no password or key is kept in the browser. The `plaintext` CLI pairs the
same way with `plaintext pair`, and `plaintext unlock` then asks Windows Hello through the app. Settings → Browsers and
the CLI lists what's paired, and **Remove** unpairs it. The extension starts Plaintext when
it isn't running, and its **Open Plaintext** brings the app's window forward. After an unlock the extension asked for, the
window goes out of the way (Settings → Security → **Return to the browser after unlocking**).

## Your account

Settings → an account holds **Add a device**: **Scan a code on the new device** reads the code a new device shows on
its Sign in screen (from the webcam, the screen, an image or a paste), names that device, and after Windows Hello sends
it your username and Secret Key; **Show the code** does it the other way round. **Security keys for signing in** adds a
FIDO2 key (Windows asks for it twice, with its PIN if it has one) that a new device then needs besides the password and
Secret Key, shows the recovery codes once with the first key, makes new ones, and removes keys with the password. Its
switch refuses sign-ins approved on the server's page (direct-only). Signing in on a new PC, the app asks the key itself
through Windows' prompt, or offers that page or a recovery code instead. **Delete account**
deletes the account on its server for good, with the password. Plaintext locks when Windows locks and when the PC
sleeps or hibernates.

## Sharing, the Inbox and agents

In the sidebar each account is over its vaults, **New vault** and **People**, and opens its page in Settings; a locked
one has **Unlock**. **Vaults and sharing** lists each account's vaults. A vault you manage can be shared with a person, who
can view, edit or manage it, for good or until a date, and its members show who is verified. **Verify** compares
fingerprints, shows your code for them to scan, and reads theirs from the webcam, the screen, an image or a paste.
**People** is everyone the account has to do with: **Add people** by username or with
an invite link, sharing vaults and giving a seat in your team at once, your team and its payment, and each person's own
page with the vaults they can open. A server's admin also disables, enables and deletes accounts there. An item's **Share** sends it to a person's
Inbox or makes a link. The **Inbox** (Ctrl+I) shows what people sent you, your agents' requests for access and their sessions waiting at a
vault set to **Ask me first** (with **Allow** and **Turn down**, checked every 30 seconds while unlocked, each new one
also a Windows notification from the notification-area icon that opens the Inbox), and its count also shows on
Plaintext's taskbar button while it's unlocked. **Agents** makes agents, with what each may see and change in every
vault it gets, its tags, Ask me first, comparing values and an expiry; each agent's page changes or takes away its
vaults, gives it more, shows its activity and its child agents, and turns it off or removes it.

## Build

On a Mac or Linux, with rustup, [zig](https://ziglang.org) and `cargo install --locked cargo-zigbuild`:

```sh
windows/build-rust.sh   # plaintext_ffi.dll and its C# bindings into windows/Generated
windows/test.sh         # the app's Core against a local server (needs the .NET 10 SDK)
```

Then, on Windows with the [.NET 10 SDK](https://dotnet.microsoft.com/download/dotnet/10.0) (no Visual Studio needed),
copy `windows/` over and run `windows\build.ps1`. It writes the app to `windows\dist\Plaintext` and the zip to
`windows\dist\plaintext-windows-x64.zip`. `build.ps1 -Msix N` also packs that folder as
`windows\dist\plaintext-windows-x64.msix`, version `<Version in App/Plaintext.csproj>.N` (use the test build's number, so
each one installs over the last), signed with the PFX file named by `PLAINTEXT_MSIX_PFX` (its password in
`PLAINTEXT_MSIX_PASSWORD`), whose subject must be the `Publisher` in `App/AppxManifest.xml`, and exports that certificate as
`windows\dist\plaintext-test-builds.cer` to attach next to the MSIX.

CI does the same on GitHub's Windows runners for every push the mirror carries over
(`.github/workflows/windows-app.yml`). A run that changes the app keeps the zip as its `plaintext-windows-x64.zip`
artifact for 30 days, and a pull request's `Windows / app` check on git.borodutch.com passes or fails with that run.
On main a run can be cancelled by the next push, so not every commit there gets a zip. Outsiders' pull requests
aren't branches here, so the mirror doesn't carry them and they get no app build.

## Passkeys

On Windows 11 24H2 or 25H2 (build .6725 or later), Plaintext can be a passkey manager: Edge, Chrome and other apps save
passkeys to your vaults and sign in with them. Turn it on in Plaintext's Settings → Security, then in Windows Settings
→ Accounts → Passkeys → Advanced options. Windows calls the COM class `AppxManifest.xml` declares (`App/Passkeys.cs`),
which needs package identity. The portable zip has none, so there the paired browser extension hands the page's passkey
calls to the app (`Core/ClientPasskeys.cs`), unless that's turned off in Settings → Security; other apps on the PC can't
use its passkeys. A PC in developer mode registers a built folder as
it is: `Add-AppxPackage -Register windows\dist\Plaintext\AppxManifest.xml`. Sites get PRF outputs (DESIGN "PRF") from
Windows' October 2026 update on; https://webauthn.io's advanced settings and Corbado's PRF demo ask for them.

## Layout

- `Core/`: everything but the windows (accounts, unlock, Windows Hello sessions, items, vaults, attachments, import and
  export, Watchtower's breach check, the generator, the Emergency Kit PDF). `Tests/` runs it on any OS against a real server.
- `App/`: the WinUI windows, built in code. `Platform.cs` holds the Windows parts: Windows Hello, DPAPI, the
  clipboard, and Auto-Type's keys and window checks. `Tray.cs` is the notification-area icon and the global shortcut,
  `Restart.cs` asks to restart an older version still running into this one, `Updater.cs` looks for a newer one and has Scoop install it,
  `QuickAccess.cs` is the Quick Access window, `Watchtower.cs` the Watchtower page, and `Dialogs.cs` the dialogs for
  vaults, Move to vault, import and export, with Windows' Open and Save dialogs. `Sharing.cs`, `People.cs`,
  `Inbox.cs` and `Agents.cs` are the sharing pages. `Core/AutoType.cs` decides what Auto-Type presses and what Quick Access lists
  first, and `Core/Import.cs` what the Import dialog says while it reads, imports and stops a file. `Account.cs` is Settings → an account (its plan, Add a device, the Emergency Kit again, the password and
  its devices), and `Scan.cs` reads a sign-in QR code from the
  webcam, the screen or an image, with `Core/Qr.cs` (ZXing) decoding it.

For checking the UI: `PLAINTEXT_HOME=<dir>` keeps the data elsewhere, `PLAINTEXT_THEME=light|dark` overrides Windows' app mode, `PLAINTEXT_LANG=<code>` (`de`, `ar`, `zh-Hant`…) overrides Settings → Language and Windows' languages,
and, in a build made with `build.ps1 -Screenshots` (never one to ship), `PLAINTEXT_SCREENSHOTS=<dir>` makes a file `shot.txt` (`quick.txt` for Quick Access, `restart.txt` for *Restart Plaintext to update?*) appearing there save the window as the PNG it
names (XAML draws it, so it works where screen capture of WinUI windows comes out black), `PLAINTEXT_LOCATION=<lat>,<lon>` (or `denied`) stands in for where the PC is, and `PLAINTEXT_NO_HELLO=1`
makes Windows Hello count as not set up, for a PC where nobody can answer its prompts.

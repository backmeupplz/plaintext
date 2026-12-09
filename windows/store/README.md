# The Windows app in the Microsoft Store

Everything a Partner Center submission asks for, except what only exists once the account does. The Store signs
the package itself, which is how Windows builds get a trusted signature (#1318).

## Before the first submission

1. Partner Center account for Borodutch Labs Inc. (company account), enrolled in the Windows & Xbox program, with
   the app name **Plaintext** (or **Plaintext Passwords**, the App Store's, if Plaintext is taken) reserved.
2. From the app's **Product identity** page, the three identity values: Package/Identity/Name,
   Package/Identity/Publisher (`CN=…`) and Package/Properties/PublisherDisplayName.
3. The package, built on a Windows PC as windows/README.md describes, with those values:

       powershell -ExecutionPolicy Bypass -File windows\build.ps1 -StoreName <Name> -StorePublisher "CN=<…>" -StorePublisherName "<display name>"

   That writes `windows/dist/plaintext-windows-x64-store.msix`, unsigned, as version `<Plaintext.csproj Version>.0`.
   Each submission needs a higher version than the last, so the Store follows the releases.

The Store build has an identity of its own, so it is a different app from the test MSIX signed with `CN=Plaintext`.
Both keep their data in the same `%LOCALAPPDATA%\Plaintext`, since the manifest turns file virtualization off.

## Listing

**Name:** Plaintext. **Category:** Security (subcategory none), or Productivity if Security isn't offered.
**Price:** free (Plaintext Cloud is a subscription sold on the web; self-hosted servers cost nothing).
**Markets:** all. **Privacy policy:** https://getplaintext.org/privacy/. **Website:** https://getplaintext.org.
**Support contact:** support@borodutch.com.

**Short description:** A password manager that encrypts your vaults on your own devices, with post-quantum
cryptography, before any server sees them.

**Description:**

Plaintext is an open-source password manager that keeps your logins, passkeys, notes and files in vaults encrypted on your own devices, with post-quantum cryptography, before anything reaches a server. You can sync through Plaintext Cloud or run the server yourself, and either way the server only ever holds ciphertext.

The Windows app holds your vaults and everything in them. You can search and edit items, generate strong passwords, keep one-time codes, attach files, share a vault with family or a team, and send a single item to someone through a link that needs no account. Watchtower points out weak, reused and exposed passwords.

You unlock with your password or with Windows Hello, and Plaintext locks itself again when you step away. The browser extension for Chrome, Edge and Firefox can unlock through the app, so the browser never needs your password.

Your account starts with a password and a Secret Key that never leaves your devices, which means nobody but you can open your vaults, not even the people who run the server. The same account works in the Plaintext apps for iPhone, iPad, Mac, Android and Linux, in the web app at getplaintext.org, and from the command line.

**Features** (one per line in Partner Center):
- Vaults encrypted on your device with post-quantum cryptography
- Sync through Plaintext Cloud or a server you run yourself
- Unlock with Windows Hello
- Logins, passkeys, one-time codes, notes and files
- Shared vaults for families and teams
- Watchtower for weak, reused and exposed passwords
- Open source under the MIT license

**Search terms:** password manager, passwords, passkeys, post-quantum, encryption, self-hosted, two-factor.

**Screenshots:** at least one at 1920×1080 or larger, from a `build.ps1 -Screenshots` build (windows/README.md:
the PC captures WinUI windows black, so the app saves its own window): the item list, an item, the generator and
Watchtower.

## Age rating (IARC questionnaire)

Category: Utility, Productivity, Communication or Other. Answer **no** to violence, fear, sexuality, gambling,
language, controlled substances and crude humour. For the interactive elements: users **can** share content with
each other (shared vaults, sent items and links), but nothing is public or browsable by strangers and there is no
chat; the app does **not** share the person's location; it offers **no** in-app digital purchases through the Store
(the subscription is bought on the web); it has **no** unrestricted internet browser. That gives 3+ / Everyone in
most markets.

## Submission options

- **Restricted capabilities:** `runFullTrust` (it is a desktop app) and `unvirtualizedResources`, with this
  justification: "Plaintext keeps its data in %LOCALAPPDATA%\Plaintext, shared with the portable build and the
  command line, and registers its native-messaging host for Chrome, Edge and Firefox under
  HKCU\Software\…\NativeMessagingHosts, where the browsers look. Both need writes outside the package's virtualized
  locations."
- **Device capability:** webcam, to scan a QR code from another device when signing in.
- **Notes for certification:** "Sign in needs an existing Plaintext account. Test account: server
  https://vault.getplaintext.org, then the Secret Key and password given in these notes." Use the extension's
  reviewer account (`extreview`; extension/store/README.md says where its details are kept).

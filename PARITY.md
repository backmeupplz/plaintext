# Which app has which feature

## Feature parity across the apps

Every feature is in every app, and a release waits until each app has every feature it ships (UI.md's intro). ✓ means the app has it, and — means it doesn't apply or the platform can't do it, with the reason in Notes. The table describes the code of every app, so a change to an app changes its cells in the same pull request.

- **Columns.** The iPhone, iPad and Mac share one SwiftUI codebase. The extension's full view is the web app's own screens (`extension/package.py` copies `web/app.js` into `app.html`), so what the web app gets, the Ext column gets too. Ext also covers the popup and the in-page account picker. Safari has no full view: *Open Plaintext* brings the Mac app forward.
- **New features.** A feature gets a row here in the pull request that adds it, and a cell holds a ticket number while an app still lacks it.
- **Releases.** Before tagging a release, run `tools/parity-gate.py` (README's release steps say so too). It fails when a cell is neither ✓, — nor ticket numbers; when a cell names a ticket that's done; when a row added since the last release still has an open ticket, since that's a new feature some app lacks; and when a cell that was ✓ at the last release now has an open ticket or —. Rows are matched by their name, so keep a row's name when you change its cells.

| Feature | iPhone | iPad | Mac | Android | Windows | Linux | Web | Ext | CLI | Notes |
|---|---|---|---|---|---|---|---|---|---|---|
| **Account and access** | | | | | | | | | | |
| Create an account (Cloud or own server, invite / setup code) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Sign in with password and Secret Key | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Emergency Kit at signup (PDF, print, copy as text) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | The CLI shows the Secret Key at signup and saves the kit's PDF, to print, with `plaintext kit`. |
| Signup saves the *Plaintext (host)* login with the kit PDF | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| New device shows a code to scan | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | `plaintext signin --qr`. |
| Approve a new device by scanning its code | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | The CLI takes the new device's code pasted (`plaintext device add`). |
| Sign in by the kit's or another device's code | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | Each app reads the code one way at least (camera, picture, screen or paste); the CLI takes it pasted (`plaintext signin --code`). |
| Show this device's sign-in code (Add a device) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | The CLI shows it in the terminal (`plaintext device code`). |
| Security keys as sign-in keys, with recovery codes | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | The iPad adds keys only on Plaintext Cloud: it has no NFC, and Apple's API covers only Plaintext Cloud's domain (DESIGN "What Apple allows"). |
| Biometric unlock | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | — | ✓ | Web and extension: browsers give pages no biometric API, so a passkey or security key unlocks instead. CLI: through the paired desktop app. |
| Unlock with a PIN | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | ✓ | — | The device's own PIN, passcode or password: iPhone, iPad, Mac and Windows as part of their biometric unlock, Android with *Unlock with your screen lock* on. Linux and the extension: a PIN of Plaintext's own, for as long as the app or browser runs (DESIGN "Unlocking with a PIN"). The web app's session ends with the page, and a passkey unlocks there. The CLI unlocks for 12 hours, or through the paired desktop app. |
| Several accounts, unlocked together | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Each account a heading over its vaults, New vault and People; a locked one with Unlock | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | UI.md "Several accounts". In the phones' vault menu too. The CLI has no sidebar: `plaintext account ls` lists the accounts. |
| Auto-lock after idle time and when the device locks | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | The web app can learn of a screen lock only where the browser has `IdleDetector` (Chromium), and only once the person turns *Lock when you lock the screen* on and allows it; Firefox and Safari give pages no such signal. The extension listens to `chrome.idle` (`locked`), which Chromium reports on Windows and the Mac; Firefox may not, nor Chromium on a Linux desktop without a screensaver service (sway, Hyprland), so its settings promise it on neither. CLI: an unlock lasts 12 hours per terminal, with `plaintext lock`. |
| Auto-lock only when the device locks | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | The web app and the extension offer it only where the browser tells them of the lock: Chromium on Windows and the Mac (the web app once *Lock when you lock the screen* is on). CLI: an unlock lasts 12 hours per terminal. |
| Clipboard clear time setting | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | Browsers can't mark a copy as sensitive. The CLI prints, never copies. |
| Minimize after copying (Settings, off by default) | — | — | ✓ | ✓ | ✓ | ✓ | — | — | — | UI.md "Item detail". iPhone and iPad: an app can't minimize itself. Web: a page can't minimize its window. Ext: the popup closes by itself once the person clicks the page. The CLI prints, never copies. |
| Return to the browser after unlocking (Settings, on by default) | — | — | ✓ | — | ✓ | ✓ | — | — | — | UI.md "Item detail". For an unlock the browser extension asked the app for, which only the desktop apps answer (DESIGN "Unlocking through the desktop app"). |
| Change password; devices and sessions; delete account | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Plan and Subscribe | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | In-app purchase only where a store sells it (App Store, Google Play). |
| Teams | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Server notices | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Language choice (22 languages) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | The CLI and MCP server stay in English (UI.md "Languages"). |
| Hide from screen sharing / app switcher | ✓ | ✓ | ✓ | ✓ | ✓ | — | — | — | — | Wayland gives apps no way to keep a window out of a capture, and browsers give pages none. A terminal shows what it prints. |
| Share-link page address setting | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | — | ✓ | The web app (and the extension's full view) links to its own server's page. CLI: `PLAINTEXT_LINK_PAGE`. |
| Website icons (brand logos, site icons, the setting) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | The web app and the extension have the built-in logos only, and so no setting: a browser can't check where a site's name resolves or keep its cookies out before asking it for an icon, as DESIGN.md "Website icons" requires. Paired with an app the extension gets each row's logo from it. Safari's extension has no WebAssembly, so the Mac app also draws its tiles (`brandTile`, passed on by safari.js). The Apple apps' AutoFill lists (Mac, iPhone, iPad) show the built-in logos too. No icons in a terminal. |
| Send feedback | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Asks for a store rating | ✓ | ✓ | ✓ | ✓ | — | — | — | — | — | Only the App Store's and Google Play's own dialogs, in the apps those stores installed (UI.md "Rating"). |
| About: server version and post-quantum note | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | Every app (the extension in its full view) and the CLI (`whoami`) show each server's version. The extension's own version is in its settings page and its full view; the web app has none of its own. |
| Admin: People (invite, disable) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | A disabled account can be enabled again or deleted from the same list (UI.md "People"). |
| Emergency Kit again from Settings | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | The CLI: `plaintext kit`. |
| **Items** | | | | | | | | | | |
| Item list with instant search | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Save closes the editor at once (kept here, sent in the background) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | DESIGN "Saving an item". Ext: the full view and the popup's login editor (paired with an app or in Safari, the popup still waits for the server). The CLI is one command, which says when the server has the change. |
| Favorites (toggle, list) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `edit --favorite`, `ls --favorites`. |
| Sort by recently changed (Settings) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | No app sorts by most recently *used* (UI.md's wording); they all sort by last change. CLI: `ls --sort changed`. |
| Filter by kind | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `ls --kind K`. |
| Filter by tag | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `ls --tag T`. |
| Suggest the tags in use while typing one | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | In the item editor and an agent's *Only items tagged*, through core `suggest_tags`. Ext: in the full view; the popup's editor has no tags. A terminal suggests nothing while a command is typed: `plaintext tag ls` lists them. |
| Categories as chips at the top of the list | ✓ | ✓ | — | ✓ | — | — | ✓ | ✓ | — | UI.md "Home". Where there's no sidebar: the iPad's at compact width, the web app's in a narrow window, the extension's popup too. The Mac, Windows and Linux have Categories in the sidebar, and Windows in the vault menu of a narrow window. CLI: `ls --kind K`. |
| Rename or remove a tag on every item | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | The CLI has `plaintext tag rename` and `tag rm`; Linux and Windows have it in the sidebar's tag menu, the Apple apps in the sidebar's tag menu and a tag's list, and Android in a tag's list, through ffi `retag`, which the other apps call too; the web app and the extension's full view over a tag's list, through wasm `retag`. |
| Item detail: reveal, copy, Large type | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | The CLI shows a value with `get ITEM FIELD` (pipe it to copy) but never copies it itself, like the clipboard row says, and a terminal has no Large type. |
| One-time code with countdown and next code | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | Paired with a desktop app, the popup previews the next code only when the app sends it (its releases after 0.1.12). |
| Add a one-time code by scanning its QR | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: takes the pasted `otpauth://` link. |
| Open a site's *Open in authenticator app* link (`otpauth://`) and pick its login | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | — | — | DESIGN "One-time code links". A web page or an extension can't register `otpauth://`, nor can a terminal: they take the link pasted. |
| Kind picker with per-kind templates | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `add --kind K` starts from the kind's template, and `--field` fills its fields by label. |
| Payment cards: the network told from the number, in the Type field, on the item and in the list | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | DESIGN "Payment cards". Ext: the popup shows it, the full view fills it in. CLI: `add` and `edit --field Number=…` fill in the Type, `get` and `ls` show it. |
| Payment cards: the billing address in separate fields (street, apartment, city, state, postal code, country), one in a single field split into them | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | DESIGN "Payment cards". The editors do it as they open and from *Add field*. Ext: in the full view. CLI: `add` and `edit --field "Address=…"`. |
| *Sign in with* on a login: the provider (Google, Apple, GitHub or any other name), shown, edited and imported from 1Password | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | DESIGN "Sign in with". Ext: the popup shows it and presses the page's button, the picker offers it, and the full view edits it. CLI: `add` and `edit --sign-in-with PROVIDER`. |
| Location on an item: an address, coordinates or a map link, opened on a map by a button | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | DESIGN "Locations and Nearby". Ext: in its full view. CLI: `add` and `edit --location PLACE`; it prints the place and opens nothing. |
| Nearby: the items within a kilometer of you | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | Linux: through the desktop's location portal. Web: browsers tell only pages on https. Ext: in its full view. CLI: `ls --near PLACE`, which is told where. |
| Use my current location for an item | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | CLI: a terminal has no location service of its own on any system. |
| Pick an item's place on a map | ✓ | ✓ | ✓ | — | — | — | — | — | — | Only Apple's system draws a map for apps. Android's is Google's library, with a key and billing, and the foss flavor has no Google libraries; Windows' needs an Azure key; Linux, browsers and terminals have none. A map link or coordinates can be pasted everywhere. |
| Look up an address's coordinates | ✓ | ✓ | ✓ | ✓ | — | — | — | — | — | Apple: the search in *Pick on a map…*. Android: the system's `Geocoder`, where the device has one. Windows' needs a map key, and Linux, browsers and terminals offer none. |
| Your own item templates: make one, from an item too, edit, delete, start an item from it | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | DESIGN "Item templates". Ext: in its full view. CLI: `kinds`, `template new`, `edit` and `rm`, `add --kind NAME`. |
| Add fields and sections in the editor | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | Every app (the extension in its full view) and the CLI (`--field 'Section/label=value'`) add a new section. |
| Rename a section, and remove one with its fields | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | UI.md "Add / edit". Ext: in its full view. CLI: `edit --rename-section 'Bank=My bank'` and `--remove-section Bank`. |
| Name a field when adding it, and rename any field | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | DESIGN "Field names and dates". Ext: in its full view. CLI: `--field 'Label=value'` names it, `edit --rename-field 'Label=New name'` renames it, and so does MCP's `update_item`. |
| Dates shown and typed in the system's regional format | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | Stored in one form everywhere (DESIGN "Field names and dates"). The popup and the share page show them so too. The CLI prints and takes that stored form, for scripts. |
| Hide notes until revealed | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Markdown shown in notes | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | The share page shows it too. The extension's popup shows notes as typed (DESIGN "Notes"). The CLI styles them in a terminal and prints them as typed to a pipe. |
| Wi-Fi item's QR code to join the network | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | Ext: in its full view. CLI: `plaintext get ITEM --qr`. |
| SSH keys: generate, import (with a passphrase too), save as a file, and the public key and fingerprint of any private key | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | DESIGN "SSH keys". Ext: in its full view. CLI: `add --kind ssh_key --generate` or `--import-key FILE`, `ssh-key ITEM [--save FILE]`, and MCP's `create_ssh_key`. |
| Archive | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `archive`, `unarchive`, `ls --archived`; `ls` leaves archived items out. |
| Recently Deleted; delete with Undo | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Move to vault (any account) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `mv ITEM VAULT [--to-account A]`. MCP's `move_item` moves within the agent's one account. |
| Select many: batch move and delete | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | CLI: scripts. |
| Merge selected items, across vaults and accounts too | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | UI.md "Merging". Ext: in its full view. CLI: `merge KEEP OTHERS`. MCP's `merge_items` stays within one vault. |
| Drag items onto a sidebar vault | — | ✓ | ✓ | — | ✓ | ✓ | ✓ | ✓ | — | No vault sidebar on the iPhone or Android; the CLI has `mv`. |
| Related items: show, open, add, take off | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | Ext: in its full view. CLI: `relate ITEM OTHERS`, `--remove`, and `get` lists them. |
| Copy item link, and open the item from one | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | `plaintext://` in the apps. A web page can't register it, so the web app copies and opens its own address. Ext: its full view copies `plaintext://` links, the apps open them, and pasted in its search one finds its item. CLI: `get ITEM --link`, `open LINK`. |
| Attachments: add, save, remove | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `attach`, `download`, `rm ITEM --attachment NAME`. |
| Password history | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Item History: what changed, open a version, Restore | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `history ITEM`, `restore ITEM --version N` (a version opens as `get --json`'s `history`). |
| Password generator | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Username generator, with the Identity items' own usernames and addresses | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `plaintext generate --username`, and `--mine` for your own. |
| History of generated values, with Clear history | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | Kept on each device (DESIGN "Generated values"). A paired browser and Safari keep it in the app. CLI: `plaintext generate --history` and `--clear-history`. |
| Fill only on these exact websites | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | In the apps now *Fill only on this subdomain*, those under it included. CLI: `--exact-websites` / `--any-subdomain`. |
| Settings: new logins fill only on their subdomain | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | The CLI keeps no settings: each `add` says it with `--any-subdomain`. A browser paired with the desktop app follows the app's. |
| Sync problems on a banner, with Leave | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Review and drop unsent changes | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `plaintext vault reset`. |
| Sync by hand | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | Every CLI command syncs. |
| Quick copy from the list | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | Username, password and one-time code: buttons on the row (Linux, the web app, the extension's popup and full view), or the row's menu (Apple, Android, Windows). The CLI never copies; `get ITEM password` prints it. |
| Passkeys on the item (see, remove) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `get` lists them, `rm ITEM --passkey SITE` deletes one. |
| Watchtower notes on the item | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | CLI: `plaintext watchtower`. |
| Swipe actions on rows | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | Windows, Linux and the web app run on touch screens too (and the web app in phone browsers), so their lists get the swipes. The CLI has no list to swipe. |
| **Vaults and sharing** | | | | | | | | | | |
| Create, rename, leave a vault | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | Deleting is leaving a vault nobody else is in, the Account vault too; one others are in stays theirs. |
| Share a vault: people, roles, expiry | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | The CLI changes a role by sharing again; the apps change it where the member is listed. |
| Members, remove with a new vault key | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| People page: everyone, their vaults, adding people with vaults or a link | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `plaintext user ls`, `vault members`, `team`, and `user invite` and `team invite` with `--vault`. |
| Verify a person (fingerprints, QR) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: compares fingerprints, no QR. |
| Choose what a share link shows | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `link --only password,totp`. |
| List your share links and delete them | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `link ls` (`--urls` prints the links too), `link rm ID`. |
| Send an item; share links | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | Links open on the link page (CLI: `plaintext open`). |
| Unused invite links: listed, copied again, taken back | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `plaintext user invites` and `user uninvite`. |
| Inbox: a team's invite, with Join and Decline | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `inbox` lists it; `team join` and `team decline` answer it. |
| Inbox: items and access requests | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `inbox`, then `agent access` / `send`. |
| Inbox: Ask-me-first approvals | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | The CLI: `plaintext inbox`, `--allow` and `--turn-down`. The web app counts them in the tab's title instead of a desktop notification. Windows notifies from its notification-area icon, and Android and the Apple apps once they may post notifications (iPhone and iPad only while Plaintext is open: iOS pauses it in the background; iOS asks once, so where the icon's badge was allowed before, notifications are turned on in its Settings). |
| Inbox badge | ✓ | ✓ | ✓ | — | ✓ | ✓ | ✓ | ✓ | — | Android launchers count only an app's notifications (UI.md "Inbox"): the Ask-me-first approvals' notifications badge the icon, and the rest is counted in the app. A terminal has no badge; `plaintext inbox` lists it. Linux sets it through the Unity LauncherEntry API, which KDE and the Ubuntu and Dash-to-Dock docks show. |
| Vault activity (audit log) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| **Agents** | | | | | | | | | | |
| Agents list with off switch | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | The CLI: `plaintext agent ls`; `plaintext user disable NAME` turns one off, `agent rm` removes it. |
| New agent: per-vault Can see × Can change | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Agent options: tags, Ask me first, compare values | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Agent key once, with how to use it | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Agent page: change access, more vaults | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Agent activity, Load more, Clear | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | The CLI: `plaintext agent activity NAME`, `--limit` for more, `--clear`. |
| Child agents | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Remove agent | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| **Watchtower** | | | | | | | | | | |
| Weak, reused, unsecured, no 2FA; breach check | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Reused passwords grouped, each with its items and *Merge…*; an item's note lists the others | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `watchtower --json` names them in `reused_with`, and `merge KEEP OTHERS` merges them. |
| Press a count to see its list | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | A terminal has nothing to press. |
| Change password from a finding | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `edit --generate` keeps the old one in history. |
| Expired or expiring soon | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Breached sites, with the breach check | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `watchtower --breaches`. |
| Passkey available | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Duplicates, and merging them into one | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `merge KEEP OTHERS`. |
| Dismiss a two-factor finding | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `watchtower --dismiss ITEM`, `--show-again`, `--dismissed`. |
| Dismiss an expiring, breached site, duplicates or passkey finding | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `watchtower --dismiss ITEM --finding expiring`. |
| **Import and export** | | | | | | | | | | |
| Import 1PUX, Bitwarden, CSV, Credential Exchange files | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | Export writes Bitwarden JSON. |
| Import from another app through the system's Credential Exchange | ✓ | ✓ | ✓ | ✓ | — | — | — | — | — | Only iOS, macOS (26) and Android have a system Credential Exchange. |
| Import Into: same names or one vault, from the vault in view | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| Import preview, progress with counts, Stop | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | CLI: `import --dry-run`, progress on stderr, Ctrl+C stops. |
| Export Bitwarden JSON | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  |
| **Autofill and the system** | | | | | | | | | | |
| Fill logins and one-time codes | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | ✓ | — | iPhone and iPad fill logins from iOS 16 and one-time codes from iOS 18. Linux and Windows fill browsers through the extension; Windows, Linux and the Mac also type through Quick Access. A web page can't fill other sites, and the CLI fills nothing. |
| Signing in: the account picker in login fields, Fill signs in, Sign in automatically, the locked prompt | — | — | ✓ | — | ✓ | ✓ | — | ✓ | — | The picker has a search, *Generate a password* and *New login*, narrows to the username typed, and under a sign-up's password offers one to use. Chrome and Firefox have it, on their own or paired with the Mac, Windows or Linux app, and Safari through the Mac app, whose Settings hold Safari's two switches (Safari has no settings page). A login form in a frame of the page's own origin counts as the page's. *Never show the list on this site* is undone in the extension's settings, and for Safari in the Mac app's. iOS's and Android's system AutoFill only fill: neither lets the provider press the app's or page's button. The web app and the CLI fill nothing. Windows Auto-Type types the login without pressing Enter. |
| Fill the browser's own sign-in box (HTTP Basic and Digest) | — | — | ✓ | — | ✓ | ✓ | — | ✓ | — | DESIGN "The browser's own sign-in box". Chrome and Firefox only, on their own or paired with the Mac, Windows or Linux app: Safari lets no extension answer it. On phones the box is the browser's and only the system's autofill could fill it; Firefox for Android's extension answers where one login is saved. The web app and the CLI fill nothing. |
| Passkeys: save and sign in | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | ✓ | — | On the iPhone and iPad from iOS 17. The extension does it through the paired Linux app or, on Windows, the paired portable zip (which Scoop and Chocolatey install), or by itself in Chrome and Firefox on a computer once *Save and use passkeys with Plaintext* is on in its settings: off to begin with, since the browser then handles the passkeys' keys (DESIGN.md "Passkeys in the browser"). A frame of another site asks too where its page allows it, and the prompt names both sites. Paired on the Mac, or with the MSIX on Windows, the browser uses the system's provider, which the apps are. Windows takes only the Store version and the MSIX as one. The web app and the CLI sign in to no sites. |
| Passkeys: a row each in the list on the page, *Don’t ask again for a passkey picked in the browser*, *Use the browser or a security key* | — | — | — | — | ✓ | ✓ | — | ✓ | — | Where the extension answers pages' passkey calls (the row above): the switch is in the Linux and Windows app's settings, and in the extension's own when it isn't paired. Elsewhere the system's provider shows the passkeys, in its own list. |
| Passkeys: pick which login gets a new one | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | ✓ | — | The prompt lists the site's logins, *New login* and, by a search, any other login (DESIGN "Where it's saved"). Android's sheet and Windows' passkey dialog have no room for the choice, so there Plaintext asks on a screen of its own right after. The extension asks in the paired Linux app or Windows' portable zip, or in its own window without the app; paired on the Mac or with Windows' MSIX, the system's provider asks. The web app and the CLI save no passkeys for sites. |
| Passkeys: PRF, for sites that encrypt with a passkey | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | ✓ | — | From iOS 18 and macOS 15, and on Windows from its October 2026 update (DESIGN "PRF"). The extension gives sites PRF wherever it answers passkeys. |
| Fill cards and identities | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | ✓ | — | The extension fills them signed in on its own, paired with the Mac, Windows or Linux app, and in Safari, from the item the app answers; with a card go its holder's name and billing address (DESIGN "Payment cards"); it also lists the cards under a page's card field, payment providers' frames included, and the identities under an address form's fields, as Android's Autofill offers *Fill a card* there. Android's Autofill fills fields marked as a card's or an identity's, from the one picked in Plaintext's list. iPhone and iPad (iOS 18) insert one field at a time, picked in Plaintext's sheet from AutoFill → Passwords in any text field's menu: iOS hands a provider no form and no page there, so the secure-page check can't apply. A web page can't fill other sites, and the CLI fills nothing. |
| Offer to save a new login | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | ✓ | — | iPhone and iPad from iOS 26.2, when iOS offers to save a password to Plaintext (`ASSavePasswordRequest`), for websites: iOS names an app with no website only by its App ID, which a login's websites can't hold. The web app and the CLI fill nothing, so there's nothing to save from. |
| Pair with the browser extension | — | — | ✓ | — | ✓ | ✓ | — | ✓ | — | Phone browsers fill through the system's autofill. The extension pairs with the desktop apps; the web app and the CLI have nothing for it to pair with. The Windows app from the Microsoft Store and the Linux snap can't pair: what they register stays inside their package, where no browser looks. Their Settings say so. |
| Quick Access shortcut window | — | — | ✓ | — | ✓ | ✓ | — | — | — | Desktop only. On the Mac, ⇧⌘Space by default (Settings can make it ⌃⇧Space or turn it off), and it opens over the app in front without taking it out of the front. |
| Tray / menu bar icon | — | — | ✓ | — | ✓ | ✓ | — | — | — | Desktop only. The Mac's menu bar icon (Open Plaintext, Quick Access, Lock, Quit) shows while *Keep running in the background* is on. |
| Opening a newer version offers to restart the older one still running | — | — | ✓ | — | ✓ | ✓ | — | — | — | DESIGN.md "Opening a newer version". On Linux a package or a new AppImage replaces the file under the running app, on Windows a newer zip is unpacked beside it, and on the Mac Homebrew replaces the app or a newer copy is opened from another folder. Phones close the app to update it, a page and an extension have no second copy, and a terminal runs one command at a time. |
| Looks for a newer version itself, and restarts into it | — | — | — | — | — | ✓ | — | — | — | DESIGN.md "Updates of the portable Windows app". Only the Windows zip, which nothing else updates: from Scoop it updates through Scoop, unpacked by hand it links to the download. The stores, Homebrew and the Linux packages update the others. |
| Stay unlocked in the background when the window closes | — | — | ✓ | — | ✓ | ✓ | — | — | — | Desktop apps only: phones and browsers lock by the system's rules, and the CLI has no window. Linux and the Mac have *Keep running in the background* and Windows *Keep Plaintext in the notification area when its window closes*, each with *Lock when the window closes* (off by default), so paired browsers keep filling. On the Mac, with *Keep running in the background* off, closing the window quits. |
| Start at login, in the tray and locked | — | — | ✓ | — | ✓ | ✓ | — | — | — | Desktop only: phones start their autofill themselves, and a page, an extension and a terminal have nothing to keep running. *Start at login* in Settings, off by default. Not in the Linux Flatpak and snap, whose sandbox keeps the entry from the desktop (or its state from Plaintext). |
| Auto-type into other apps | — | — | ✓ | — | ✓ | ✓ | — | — | — | Desktop only. Linux types through the virtual-keyboard protocol (Sway, Hyprland) or the desktop portal's RemoteDesktop (GNOME, KDE Plasma), and copies where the desktop has neither. The Mac types with the system's keyboard events, which the App Store sandbox allows once the Accessibility permission does: Quick Access asks for it the first time Return would type. |
| SSH agent: `ssh`, `git` and Git commit signing with the vaults' keys, when to ask, which keys | — | — | ✓ | — | ✓ | ✓ | — | — | ✓ | DESIGN.md "The SSH agent". Phones and tablets let no app serve others an agent, and a browser can't open a socket. CLI: `plaintext ssh-agent`, on macOS and Linux; on Windows the app serves the terminal too. |
| Keyboard autofill suggestions | ✓ | ✓ | — | ✓ | — | — | — | — | — | The phones' keyboard bars (iOS QuickType, Android's inline suggestions); desktops have none. |
| **Desktop layout (#1500, Linux first)** | | | | | | | | | | |
| Sidebar: Favorites, kinds, vaults, Tags, then the rest | — | ✓ | ✓ | — | ✓ | ✓ | ✓ | ✓ | — | UI.md "Desktop sidebar". The iPad's columns share the Mac's sidebar; phones, Android tablets and the CLI keep their own layouts, with Categories in the vault menu. The kinds sit under Categories, closed until pressed. |
| Each account's vaults and the Tags fold, as Categories does | — | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — | UI.md "Desktop sidebar". In Android's vault menu too. The iPhone has no sidebar, and its system menu closes at a tap: the tags have a menu of their own there, and accounts don't fold. The CLI has no sidebar. |
| Unlock look (wordmark, round fingerprint target, or) | — | — | ✓ | — | ✓ | ✓ | ✓ | ✓ | — | UI.md "Unlock" → "The look". Web and extension: a passkey or security key is the round target, since browsers have no fingerprint reader of their own. Phones, tablets and the CLI keep their own layouts. |
| Loading: skeleton rows, busy buttons with dots, no spinners | — | — | ✓ | — | ✓ | ✓ | ✓ | ✓ | — | UI.md "Loading" covers the desktop apps and the web app; phones, tablets and the CLI keep their own loading. The extension's popup keeps its layout, with the same three dots for what's loading. |
| No empty item pane; search miss offers New item | — | — | ✓ | — | ✓ | ✓ | ✓ | ✓ | — | Desktop layouts; phones, tablets and the CLI keep their own. |
| Getting started card | — | — | ✓ | — | ✓ | ✓ | ✓ | ✓ | — | Desktop layouts; phones, tablets and the CLI keep their own. |
| One item always selected | — | — | ✓ | — | ✓ | ✓ | ✓ | ✓ | — | UI.md "Desktop selection". Phones, tablets and the CLI keep their own layouts. |
| Keyboard-first: type to search, Escape, shortcuts window | — | — | ✓ | — | ✓ | ✓ | ✓ | ✓ | — | Desktop layouts; phones, tablets and the CLI keep their own. |
| List width drag, remembered | — | — | ✓ | — | ✓ | ✓ | ✓ | ✓ | — | Desktop layouts; phones, tablets and the CLI keep their own. |
| Header: Import and New item, no Sync button | — | — | ✓ | — | ✓ | ✓ | ✓ | ✓ | — | Desktop layouts; phones, tablets and the CLI keep their own. |
| **Agent tooling** | | | | | | | | | | |
| MCP server; `run`, `read`, `inject`; child agents; wallets | — | — | — | — | — | — | — | — | ✓ | What an agent runs, in the CLI by nature. The apps show the `run` and MCP snippets. MCP's `sign_in_with_passkey` signs in with a passkey in the agent's own browser. `run` hides the secrets it injected in output that isn't a terminal (`--no-masking` leaves them). |

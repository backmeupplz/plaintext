# Plaintext UI and UX

Every Plaintext app follows this document, so the iPhone, Mac, Android and browser versions feel like one product. Each app should still feel native: use the platform's own controls, navigation, sheets, haptics and type scale, and carry Plaintext's identity through color, typography, iconography and copy rather than through custom widgets.

The bar is "calm, fast and obvious". Opening the app, finding a login and copying the password should take under three seconds and no thought.

## Identity

| Token | Light | Dark | Use |
|---|---|---|---|
| `bg` | `#fbfbf8` | `#111110` | window and screen background |
| `surface` | `#f3f2ec` | `#191917` | cards, list groups, sidebars |
| `code` | `#efeee7` | `#1d1d1b` | secrets, fields shown in monospace |
| `line` | `#e4e3dc` | `#282825` | separators, borders |
| `fg` | `#1b1b19` | `#ecebe5` | primary text |
| `muted` | `#66665f` | `#9a9991` | secondary text, labels |
| `accent` | `#1f7a4d` | `#4cc38a` | primary actions, selection, the "text" in the wordmark |
| `accent-fg` | `#ffffff` | `#0d1f16` | text on accent |
| `warn` | `#b4561c` | `#f0a060` | Watchtower findings, "not verified" |
| `danger` | `#b42318` | `#f97066` | destructive actions |

- **Type.** The platform's system font for everything (SF Pro, Roboto/Google Sans, Segoe UI); the platform's monospace (SF Mono, Roboto Mono, Cascadia/Consolas) for passwords, one-time codes, Secret Keys, fingerprints and the `plaintext` wordmark. Support Dynamic Type / font scaling everywhere.
- **Wordmark.** `plain` in `fg` + `text` in `accent`, monospace, bold. App icon: the keyhole mark from `docs/favicon.svg` on accent green.
- **Corners and spacing.** 10–14 pt radius on cards and sheets, 8 pt on buttons and fields; spacing on a 4 pt grid; generous list row height (≥ 52 pt) so rows are easy targets.
- **Icons.** SF Symbols on Apple, Material Symbols (rounded) on Android, Lucide in the extension. Item kinds get a consistent icon set (login, card, note, identity, key, server, wifi, document, passport…). Never fetch website favicons: that leaks your list of sites (Bitwarden's BW06). Show a monogram tile (first letter of the title on a tint derived from the title) instead.
- **Motion.** Short and purposeful (150–250 ms). Copying a field gives a check animation and a light haptic. Respect Reduce Motion.

## Voice

Plain, warm, specific. Full sentences in explanations; short labels on buttons ("Copy password", "Share vault", "Save"). Never blame the user. Errors say what happened and what to do next ("That password didn't match. Check it and your Secret Key, then try again."). Security warnings explain the consequence in one sentence, not a lecture. No staccato fragments in marketing copy.

## Core screens

### First run

1. **Welcome**: wordmark, a two-sentence tagline ("Your passwords, encrypted on your devices with post-quantum cryptography. Even a breached server sees them only as ciphertext."), two buttons: *Create account* and *Sign in*.
2. **Server**: two choices.
   - **Plaintext Cloud**, which we host. It's a preset address, so there's nothing to type. Its note says the vaults reach it already encrypted, so neither we nor anyone who breaks in can read them.
   - **My own server**, a field for any address: a domain, an IP or a Tailscale name, with an optional port. The note under it says this is the Plaintext server they or their family run, and that the vaults reach it already encrypted too, so nobody who breaks in can read them. `http://` is accepted only for localhost, private networks and `.local`/`.ts.net` names, with a one-line warning that anyone on the network can see which server they use.

   Remember recent servers. Call `GET /v1/info` before moving on; it doubles as the reachability check.
3. **Create account**: username, then password with a live strength meter. A wand next to the field's eye, labelled *Generate a password* for screen readers, opens the generator (memorable words the first time), and a line under the meter says it suggests one that's easy to remember. What else it asks for depends on `/v1/info`:
   - `setup`: a *Setup code* field, with a sentence saying it's the code the person who runs the server set.
   - `first`: no invite field, and a sentence saying nobody has an account there yet, so theirs becomes the server's admin.
   - Not `open` (and not `first`): an invite-code field, or the code arrives pre-filled from an invite link/QR.
   - `open`: an optional invite code, offered only when the user arrived from an invite link.
4. **Emergency Kit**: the Secret Key in large monospace, server address and username, an explanation in two sentences of why it matters and that nobody can recover it. Actions: *Save as PDF*, *Print*, *Copy as text*, *I've saved it*. The PDF has a blank line to write the password on. *Copy as text* copies the server address, username and Secret Key as labelled lines, for a password manager, through the app's clipboard handling (sensitive, cleared like other copies). Don't let them continue without saving, printing or copying the kit.
   Right after the account is made, while the password is still in hand, the app saves a login for it in its Personal vault, like 1Password's own account item: titled *Plaintext (host)*, with the username, the password, the server address as its website, the Secret Key in a concealed field (for where the PDF can't be opened) and the kit's PDF attached. It never holds up or fails signup. The kit step says the copy is there, and still asks for the kit to be saved, printed or copied, because a copy inside the vault can't open the vault; if saving the login failed, or signing in right after signup did, it says so instead. The save runs while the kit step is already showing, so a slow network never holds the kit back. Changing the password later doesn't update this login; the app says to update it after the change. `plaintext signup` saves the same login without the PDF, since the command line makes none; the web app attaches a PDF its core writes, the same page as the apps'.
5. **Unlock with Face ID / Touch ID / fingerprint**: offer it right away, with a one-line explanation.

**Several accounts.** One app holds any number of accounts, on the same server or different ones (a family server, a work server, Plaintext Cloud). Settings → Accounts lists them by username and server, with *Add account* (the same Server → Create/Sign in flow) and *Sign out of this account*. Unlock opens all of them at once.

- Home shows every account's vaults together. The vault picker groups them by account, and with more than one account each row's secondary line names the account.
- New items go to the default vault of the account selected in the picker.
- Sharing, people search and the Inbox are per account, because vaults can't be shared across servers.
- *Move to vault* can move an item to another account's vault, which re-encrypts it there.

**Sign in on a new device:** server → username → *Show a code to scan* (a QR the new device shows; a signed-in phone or Windows PC scans it under Settings → the account → Add a device → *Scan a code on the new device*, confirms who asks with biometrics, and sends the username and Secret Key sealed to it), *Scan from another device* (QR shown by any signed-in device under Settings → Add a device, containing server, username and Secret Key) or *Enter Secret Key* → password. Showing a code comes first, since it needs no camera on the new device; typing the key is the fallback. The shown code waits five minutes, then offers *Refresh the code*.

### Unlock

Biometric prompt immediately on launch; a password field below it as the fallback. The screen names the account it opens ("alex on vault.example.com"), even when there's only one; with several, the account picker names each. Auto-lock after a user-chosen idle time (default 10 minutes) and on device lock. The app switcher snapshot is blurred.

*Sign in with your Emergency Kit* on the unlock screen adds an account (or re-adds one whose Secret Key the device lost). It goes straight to signing in (server → username → scan the kit's code or type the Secret Key → password), with *Create a new account instead* as the secondary choice on the server step. It first asks for Face ID / Touch ID or the device passcode: whoever opens one account reaches the app-wide settings. Without a device passcode it isn't offered. A lock closes that sheet.

### Home (item list)

- A search field always at the top, focused on desktop and in the extension. Search matches title, username, URL, tags and non-secret fields, instantly, as you type.
- Sections: **Favorites**, then all items sorted by title (or most recently used, a toggle). A vault picker (All vaults / each vault) in the sidebar on Mac/iPad and in a menu on phones.
- Each row: monogram tile, title, secondary line (username, or card's last four, or note preview), and on hover/long-press the quick actions *Copy username*, *Copy password*, *Copy one-time code*.
- Swipe actions on phones: copy password (leading), favorite / archive (trailing).
- Empty states teach: "Add your first login, or import from 1Password or Bitwarden." with both buttons.
- **No empty item pane** (desktop, the Linux app now; the Mac, Windows and the web app to follow). A list with nothing in it, and no search, takes the list's and the item's place with its empty state. A search that finds nothing says so in the item pane (in the list when they're one page at a time); in All items or a vault you can add to, with *New item*, which starts one with the search as its title. Watchtower with nothing to fix says so there too.
- **Getting started** (desktop, the Linux app now). A card over the item list (All items, a vault, a kind or a tag, not during a search) with the steps that make the everyday paths work, each with a button that does it: *Import your passwords* (gone after an import, or at 20 items), *Connect your browser* (gets the extension; gone once a browser has paired) and *Choose a Quick Access shortcut* (gone once the desktop names the keys; where it can't, the line Settings shows and *Copy command* or *Done*, which end the step). Its ✕ hides the card on this computer. With no items, the card sits over the empty state, without the import step the empty state already offers.
- **Desktop sidebar** (the Linux app now): All items and Favorites, a row for each kind of item the vaults hold (Logins, Secure Notes…), each account's vaults, Tags when there are any, then Watchtower, Inbox (with its count), Vaults and sharing and Agents, and Archive and Recently Deleted last. Kinds and tags count what's outside Archive; when the last item of a kind or with a tag goes, the list goes back to All items.
- **Keyboard-first** (desktop, the Linux app now). Typing in the item lists outside a field goes to the search (from an empty list's place, or from an item opened in a narrow window, it goes back to the list), and Escape clears it. Ctrl+? (and *Keyboard Shortcuts* in the main menu) lists the window's shortcuts. The list's header has no Sync button (sync runs by itself; F5, Ctrl+R and the main menu still sync, and problems show on the banner), and the item pane's header bar has no title, since the item's title is in the pane.
- Mac and iPad: three-column layout (sidebar: vaults, categories, tags, Watchtower, Inbox; list; detail). Keyboard: ⌘F search, ↑↓ move, ⌘C copies password of the selected item, ⌘⇧C username, ⌘N new item, ⌘E edit.
- **Desktop selection** (the Linux app now; the Mac, Windows and the web app to follow). While the list and the item show side by side, one item is always selected: the one selected before, else the one last selected (kept across launches), else the first in the list, and the top match as the search changes; unselecting the only one selects one again. So ↑↓ and the copy shortcuts work without a click. When the window is narrow enough for list and item to be one page at a time, nothing is selected until a person picks an item, since a click there opens it; an item opened beside the list stays open when the window narrows.
- **Selecting many** (desktop, the Linux app now). Ctrl+click adds or removes an item, Shift+click (or Shift+↑↓) selects a range, and Ctrl+A (also *Select all* in the main menu) selects every item the list shows, after a search only the matches. Escape anywhere in the window goes back to one item. With several selected, the item pane says how many, with *Move to vault…* and *Delete*, and a line on how to add, remove and go back; when list and item are one page at a time, a bar under the list offers the same. *Move to vault…* offers every vault you can write to, in any account, and moves them one after another (each one's attachments re-encrypted for its new vault) with progress ("Moving 57 of 180…"): items already there are skipped, and items that fail are listed at the end while the rest stay moved. *Stop* ends it after the item in flight and says how many moved; a lock does too, said after the unlock. *Delete* moves them all to Recently Deleted with one undo toast. Recently Deleted's list selects one item at a time.
- Android tablets, unfolded foldables and any window 600 dp or wider (a phone on its side, split screen): a navigation rail with the four tabs, the tab's list on the left and what it opens (an item, a settings page) in a pane beside it. The editor opens in a dialog over them, or takes the window when it's under 480 dp tall. An open item and a half-filled editor stay put through rotation, folding and unfolding.

### Item detail

- Title with monogram, vault name and kind.
- Fields as rows: label (muted) above value. Concealed values show as dots with a reveal (eye) button and a copy button; *Large type* view for passwords and Secret Keys (one character per box, alternating tint for digits and symbols). Monospace for secrets.
- Notes are plain text, never live links. An item set to *Hide notes until revealed* shows them as dots with reveal and copy, like a concealed field; they're never in a list row or search result, and a reveal ends when you leave the item or lock. A share link's page shows them hidden too (`plaintext open LINK` prints everything, since a link may open only once), and `plaintext get` prints them only with `--reveal`.
- One-time code with a countdown ring, copy on tap; the next code previewed in the last 5 seconds.
- URLs open in the browser; usernames and passwords copy on tap.
- Copied secrets clear from the clipboard after 90 seconds and are marked as sensitive/concealed on platforms that support it (iOS `UIPasteboard` local-only with expiry, Android `ClipDescription.EXTRA_IS_SENSITIVE`).
- Watchtower notes inline ("This password is reused in 3 other items. Change it").
- Footer: attachments (open/share/save; the web app only saves them as files, see DESIGN "The web app"), password history, earlier versions (restore), created/updated dates.
- Actions: Edit, Favorite, Share (to a person, or a link), Move to vault, Archive, Delete (with undo toast rather than a confirmation dialog). Delete moves the item to Recently Deleted.

### Recently Deleted

- Next to Archive in the sidebar and the vault picker. Deleted items stay there for 30 days, latest first, then any device that syncs the vault and can write to it deletes them for good.
- An item there opens read-only, with when it was deleted, *Restore* (back to its list, or Archive if it was archived) and *Delete for good*, which asks first.
- The undo toast after a delete restores the item from Recently Deleted.

### Add / edit

- New item starts with a kind picker (grid of icons: Login, Password, Secure Note, Card, Identity, Document, SSH Key, API Credential, Bank Account, Database, Server, Wi-Fi, Passport, Driver License, Membership, Crypto Wallet, more…). Login is preselected; typing a title right away creates a login.
- Each kind has sensible built-in fields (see PARITY.md for 1Password's lists); *Add field* offers the typed fields; sections can be added and reordered.
- The password field has the eye, a refresh button (a new password from the last generator settings) and the wand, which opens the generator, with the strength meter under it. Generated passwords are on by default for new logins.
- **The generator** (signup, change password, item editor) is a sheet with a live preview and its strength, *Another one*, *Copy* and *Use*. It makes random characters (length 8–64, digits and symbols toggles), memorable words (3–10 words, separator, capitalize, add a number) or a PIN (4–12 digits). It remembers the last settings, separately for account passwords (which start on words) and item passwords (which start on random characters; new logins use them too, though never as a PIN). For an account password it offers no PIN, and *Use* stays off, with a note, while the result is weaker than signup and change password accept. The preview isn't selectable, so copies go through the app's clipboard handling.
- Under the notes, *Hide notes until revealed* (off by default, a Secure Note too) keeps them off the screen until you reveal them. Imported notes start shown, since other managers' exports have no such setting.
- One-time code: paste an `otpauth://` link, type a secret, or scan a QR code (camera on phones, screen region on Mac).
- Save is always visible; unsaved changes prompt on dismiss.

### Vaults and sharing

- Vault list shows name, icon, item count, member avatars and your role.
- **Share vault** sheet: find people by username (on invite-only servers, also browse everyone), pick a role (*Can view*, *Can edit*, *Can manage*), optional expiry. Members list shows each person's role, expiry and a verified badge or a *Verify* button.
- **Verify** screen: both people's fingerprints in large monospace plus a QR to scan; scanning the other person's QR marks them verified. Copy explains why in one sentence ("This makes sure your server can't swap their key for its own.").
- Removing someone explains that the vault key will be replaced and runs it with a progress indicator.
- **Share item** sheet: *Send to a person* (Find by exact username, which shows who was found and whether they're verified before *Send* is enabled; sealed to their key, optional expiry) or *Create a link* (expiry 1 hour – 30 days, *Only one view* toggle), then the system share sheet. Links show "Anyone with this link can see this item until it expires."

### Inbox

Shared items and agents' access requests, newest first. An item shows who sent it (verified badge) with *Save to vault* and *Dismiss*. A request shows the agent, its owner (you), the text, and actions *Give access to a vault…*, *Send an item…*, *Dismiss*. *Give access to a vault…* offers only vaults you own (never Personal) that the agent isn't in already, since giving it view access to one it can edit would lower its role and replace the vault key; to change an existing member's role, share the vault with it again from the vault's Members. The grant only adds: it checks the vault's members again after syncing it, so when another device gave the agent access since this one last synced, it says the agent already has access and changes nothing. Badge count on the Inbox entry and the app icon. The web app shows it on the Inbox entry and in the tab's title (and on the icon of an installed copy). The Mac's Dock shows it without asking, and Windows shows it on the taskbar button while Plaintext is unlocked; iOS asks to badge the icon when the Inbox first has something in it. Android launchers badge only from notifications, which Plaintext doesn't send, so Android has the Inbox badge only, and so does Linux, which has no desktop entry to badge yet.

### Agents

A section under Settings (and the sidebar on desktop): list of your agents with their vault access, expiry, last activity (from the audit log) and an off switch. *New agent* walks through name → vault(s) and role → expiry → shows the `ptk_…` key once with *Copy* and a short "how to use it" with the `plaintext run` and MCP snippets. The audit log per vault is a simple timeline. The web app has it all on one page, Agents in the sidebar (and *Open Agents* under Settings), with Activity at the end for the vaults you own; there an agent gets one vault, as in the apps, and the off switch is offered only for your own agents, even to an admin.

### Watchtower

A summary card (counts of weak, reused, breached, unsecured, missing 2FA) and a list per finding with one-tap fixes ("Change password" opens the site and the item in edit mode with a fresh generated password, which is first kept in the item's history so leaving for the site can't lose it). The breach check is opt-in on first use, with a sentence explaining that only 5 characters of a hash leave the device.

The web app has it in the sidebar, next to Archive, over every account unlocked in the browser. Its *Change* opens the item in edit mode with the fresh password (already kept in the history) and a note above the fields with *Open <site>*, a link to the item's first web address, since a browser blocks a page that opens tabs on its own after waiting on a save. The breach check's opt-in is kept per browser, its results only until Plaintext locks, and a password changed since is left out of them until the next check.

### Settings

Accounts (each one's username and server), Account (username, fingerprint, its plan on a hosted server, change password, Emergency Kit again (save as PDF, print or copy as text), devices/sessions with sign-out, *Delete account*), Security (auto-lock time, biometrics, clipboard clear time, hide on screen share), Autofill (enable instructions per platform), Import / Export, Agents, Share links (the link page address, default `getplaintext.org/s/`, for self-hosters who host their own copy), About (server version, open source link, and a short note: Plaintext uses post-quantum cryptography, naming ML-KEM-768 + X25519 for sealing vault keys, ML-DSA-65 + Ed25519 for signatures and X25519MLKEM768 for HTTPS; Plaintext Cloud or your own server keeps the vaults only as ciphertext, so nobody who breaks in can read them or crack the password offline; and the server still sees usernames, device names, IP addresses, who shares which vault, item counts, sizes and timing). The extension's settings page ends with the same note, whose HTTPS sentence says recent Chrome and Firefox offer X25519MLKEM768. Admins also get People (invite, disable) on the server. On open servers everyone gets *Invite someone*.

**Import / Export.** Import is in Settings and, on desktop, in the main menu and the menu of the list's + button (*Import into <vault>…* in the list of a vault you can write to, *Import…* elsewhere), and in an empty list. Into starts on the vault you pressed Import from (the vault in view), or on *Vaults with the same names* in All items and the other lists; when you can only view that vault, it starts on same names and says why. Import asks where from (1Password .1pux, Bitwarden .json, or CSV for Chrome, Firefox, Safari, KeePass and others), the account when there are several, and Into: *Vaults with the same names* (as in the old password manager, made if needed; Personal is the default vault; other names match only vaults you made and nobody else is in, so a vault you shared gets a new one beside it) or one vault you can write to, then the file. It says to export unencrypted, import, then delete the export file. Afterwards it says how many items came in and, for a 1PUX, that 1Password's export file has no passkeys. A push or an upload that failed is said with the items kept on the device for the next sync and not to import the file again. Export offers every vault or one as a Bitwarden JSON file, saying what it leaves out and that anyone who opens it can read every password. The web app does both from Settings in sheets; it takes files up to 256 MB, since it holds the whole file in the browser's memory, exports one account at a time, and saves `Plaintext export.json` as a download. Its empty list offers *Import…* next to *New item*.

**Plan.** On a server with plans (Plaintext Cloud), an account that has one shows it under Account: "Trial, until Dec 29, 2026", or "Personal, ended Dec 29, 2026" with a line saying the account is read-only until the plan is renewed, while reading, exporting and deleting items for good still work, and that if it stays read-only for 12 months with no sign-in it may be deleted, along with the vaults nobody else uses. Sync names a lapsed plan on the problem banner too, and a change waiting on it doesn't also show the sync as failed. During a trial or after a plan has lapsed, the server hands the app a checkout link naming the account, shown as *Subscribe* with the payment page's host only when it's a Stripe page on Stripe's own host and only where the app store allows paying outside the app: on Apple's US storefront, on Android when Google Play didn't install the app, and always on Windows, Linux and the web app. The web app shows the plan under each account in Settings, with the days a trial has left ("Trial, until Dec 29, 2026 · 14 days left"), and opens *Subscribe at <host>* in a new tab. Accounts without a plan show nothing about plans.

**Team.** On a server with teams (DESIGN.md "Teams"; the screen is hidden where the server has none), Account has *Team*, described as "Pay for your family or team". What it shows depends on who you are:
- **No team, no invites:** a line saying one person pays for everyone's plan and nobody can see anyone else's items, and *Make a team* (name, seats with the owner's own seat counted, "$0.99 a month or $3.49 a year per person" on Plaintext Cloud).
- **Invited:** each team that invites you, as "<owner>'s team <name>", with *Join* and *Decline*. Joining says the team then pays for your plan and your own subscription, if any, goes on until you cancel it where you bought it.
- **A member:** "You're in <owner>'s team <name>", how long it's paid for, any other team's invite (with *Join*, which the server refuses until you've left), and *Leave team*, which says the team keeps paying for your plan for as long as you were in it (up to 30 days), then your own plan applies. Members never see the other members or the seats. A former owner whose card still pays for the team (after a handover) also gets *Manage subscription*, and *Leave team* says that leaving cancels that subscription.
- **The owner:** the team's name, seats paid for (and asked for, when they differ), and whether it's paid and until when. Then the members, each with a verified badge (or *Verify*), when they joined, when they last signed in and "No seat" when the team doesn't cover them; and the pending invites, each with *Cancel invite*. *Invite* asks for a username (or makes an invite link that also brings whoever signs up with it into the team, shown with *Copy* and the system share sheet). A team invites nobody until it has paid, and says so. A member's *Remove* says they keep the team's cover for as long as they were in it, up to 30 days, and that their items stay theirs; when they're in vaults you own, it lists them with *Also remove from these vaults* (on by default), which removes them with a new vault key as the vault's Members do. *Team vault* makes a vault and opens its Share sheet, to add members with a role. *Hand over* picks another member as the owner (the subscription keeps billing your card until they subscribe). *Delete team* says its subscription is cancelled and everyone keeps its cover for as long as they were in it, up to 30 days.
- **Paying:** *Pay for N seats* (the team's checkout, while it has never paid, its payment ran out, or an earlier owner's subscription pays for it) and *Manage subscription* (Stripe's portal, for whoever bought it) follow the rules for *Subscribe* under Plan: shown only on Stripe's own host and only where the app store allows paying outside the app (Apple's US storefront, Android when Google Play didn't install the app, always on Windows, Linux and the web app). Changing the seats of a team paid for by your own subscription charges or credits the card at once, so it's offered only there too (otherwise it changes only what *Pay for N seats* sells); elsewhere the screen shows the seats and members and manages them but says nothing about buying or where to buy. A refused seat change shows the server's words, which say what to do.
The web app has the same screen under each account in Settings; the CLI has `plaintext team`.

**Notices.** A notice from an account's server (DESIGN.md "Notices"), such as a coming change to its terms, opens over the app once it's unlocked: "A notice from <server>", the text as plain text (it scrolls), *Read more on <host>* when it has a link, and *OK*. Either button dismisses it on every device. The web app and the extension show it as a banner with the same buttons, where only *OK* dismisses it (the extension's popup shows it each time it opens until then); the CLI says `plaintext account notice` shows it, and `--ok` dismisses it.

**Deleting the account.** In the Apple, Android, Windows and Linux apps and the web app (the extension doesn't have it yet), under Account, below *Sign out of this account* and only while the account is unlocked, *Delete account* opens a sheet (a dialog on Android) that says what goes, in the CLI's words (DESIGN "Deleting an account"): the account with its agents, inbox and share links, and every vault nobody else uses, while shared vaults stay with the other members and nothing can be recovered. For an account with a plan it adds that the plan ends and any subscription is cancelled right away, and that on Plaintext Cloud the paid time left is refunded on request to support@borodutch.com from the email address paid with; where storage is limited, it adds the CLI's note about shared vaults that count against the account. It asks for the password and nothing else; the web app also asks for the username typed out, as the CLI does. A refusal shows in the sheet with the reason, as the CLI words it: the only owner of a vault others use (naming the vaults), the admin while others use the server, or a shared vault they created that nobody else has room for. Once the server has deleted it, the app forgets the account as a sign-out does and leaves the account's screen; the server has already ended its sessions and cancelled its Stripe subscription.

## Autofill and the browser extension

- Extension popup: 360×560, search focused, the current site's matching logins first, one-click fill, copy buttons, the generator one click away. The keyboard shortcut (Cmd/Ctrl+Shift+L) fills the best match.
- The popup's quick actions: **New login** (+) opens a short editor (title, username, password with the wand, website, notes, and a vault picker when there's more than one) filled in for the page under the popup, with a generated password; **Edit** on a login's view opens the same editor on it. Saving writes the whole item back, so fields the popup has no box for stay as they were, and a change made elsewhere meanwhile is refused with a word to open the login again. Safari's popup has neither: the Mac app adds and edits.
- **Open Plaintext** (in the popup's bar, and on the toolbar button's right-click menu) opens the full view in a tab: the web app's screens, the same in every way, on the extension's accounts. Unlocking in the popup, in the full view or for filling unlocks all of them, and locking anywhere, or the idle time, locks all of them; reloading or closing the full view locks nothing. Its Settings say so under Lock Plaintext. With no account yet, the popup offers **Create an account** (the full view) next to **Sign in**. In Safari, Open Plaintext brings the Mac app forward instead. Paired with the Windows or Linux app, the full view says the vaults are in the app, and Open Plaintext asks that app to come forward (until the Linux app answers it, the popup says to open the app there).
- Inline: a small Plaintext icon inside login fields offers matching logins; on signup forms it offers a generated password and saves the new login after submit (with a confirm toast).
- Cards and identities: on a checkout or address form the popup lists them first with Fill, and a card's or identity's own view offers Fill on any page. They fill only fields the person can see (a field further down the page counts), a card only into a secure page and never its PIN.
- Matching uses the eTLD+1 by default, exact host as an option per item.
- iOS/Android: the system AutoFill/Autofill UI with Plaintext's list, search and generator; passkey creation and sign-in through the system credential provider.

## Accessibility

Every control has a label (VoiceOver / TalkBack / screen readers), touch targets ≥ 44 pt, contrast ≥ 4.5:1 for text in both themes, full keyboard navigation on desktop and in the extension, Dynamic Type up to the largest accessibility sizes without truncating secrets (they wrap or open in Large type).

## Done means

An app screen is done when it matches this document in both light and dark mode at the smallest and largest supported sizes, works with VoiceOver/TalkBack, and has screenshots of each state (empty, filled, error, loading) attached to its ticket.

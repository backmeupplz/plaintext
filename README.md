# Plaintext

A self-hosted password manager for a server you don't trust. Every item is encrypted on your devices with a key derived from your password and a 128-bit Secret Key that the server never sees, so a stolen database, a curious admin or a compromised host sees only ciphertext and can't brute-force your password offline. Vaults can be shared with family, teammates and AI agents, with roles, expiry and an audit log, and the server can't swap anyone's keys to read along. Vault keys and shared items are sealed with X25519 and ML-KEM-768 together, and everything is signed with Ed25519 and ML-DSA-65 together, so what the server stores stays sealed, and its signatures stand, against a future quantum computer. The apps' and the command line's HTTPS offers the post-quantum X25519MLKEM768 key exchange first. The same holds whether your account is on Plaintext Cloud, which we host, or on your own server: either one keeps your vaults only as ciphertext, so nobody who breaks into it can read them. The server does see usernames, device names, IP addresses, who shares which vault, item counts, sizes and timing, and DESIGN.md ["Known limits"](DESIGN.md#known-limits) lists these along with the few post-quantum exceptions.

Site: https://getplaintext.org. Status: the protocol, server, command line and MCP server work and are tested end to end; the iPhone, iPad and Mac app is on the App Store (https://apps.apple.com/app/id6840159660), the Android app is on Google Play (https://play.google.com/store/apps/details?id=com.borodutch.plaintext), the Linux and Windows desktop apps come with each release (the Windows installer is signed with our own certificate until it is in the Microsoft Store), and the browser extension is on the Chrome Web Store (https://chromewebstore.google.com/detail/gnnkojaoiihmpgkdnoakmeoiolfecnho), with Firefox Add-ons and Edge Add-ons in review. Read [DESIGN.md](DESIGN.md) for the threat model and protocol, [UI.md](UI.md) for how the apps look and behave, and [PARITY.md](PARITY.md) for coverage of 1Password's features.

## Run the server

```sh
docker run -d --name plaintext -v plaintext:/data -p 127.0.0.1:8080:8080 \
  -e PLAINTEXT_URL=https://vault.example.com ghcr.io/backmeupplz/plaintext-server
```

The image (amd64 and arm64) holds only the static server binary, and `docker build -t plaintext .` builds an image from source instead. Each [release](https://github.com/backmeupplz/plaintext/releases/latest) also has `plaintext-server` binaries for Linux (static) and macOS, which read the same settings as the image.

Put it behind HTTPS at any address you like (your own domain, a LAN address or a Tailscale name) and set `PLAINTEXT_URL` to that address. The port above only listens on the machine itself, so drop the `127.0.0.1:` if your proxy runs somewhere else. The first account to sign up becomes the admin, with no code to type, so create yours as soon as the server is up; everyone after that needs an invite from an admin (`plaintext user invite`). Settings, all optional except `PLAINTEXT_URL` on anything but your own machine:

| Variable | |
|---|---|
| `PLAINTEXT_URL` | The address clients use, such as `https://vault.example.com` (comma-separate several). Logins are signed for the server's address, and the server refuses logins signed for any other. Without it, only `localhost` can sign in. An `https://` address also makes every response send `Strict-Transport-Security`. |
| `PLAINTEXT_SIGNUP=open` | Anyone can sign up without an invite, for running a hosted service. People are then found by exact username, nobody but admins can list everyone, and each address gets at most 10 signups and 30 failed logins an hour. Needs `PLAINTEXT_SETUP_CODE` too. |
| `PLAINTEXT_SETUP_CODE` | Only for `PLAINTEXT_SIGNUP=open`, which refuses to start without it while it has no accounts: a random string without dots that the first account must give (`--invite` on the command line, *Setup code* in the apps), so you become the admin rather than the first stranger to find the server. |
| `PLAINTEXT_TRUST_PROXY=1` | The server sits behind one reverse proxy that sets `X-Forwarded-For`, so rate limits count the address the proxy saw rather than the proxy's own, and the security-key approval page and a phone asked to sign in a new device by its code show where it started from instead of the proxy's address. Set it behind a proxy even with closed signups: each address may show 20 sign-in codes an hour, so without it everyone shares the proxy's 20. Leave it unset if clients can reach the server directly, or they could pick their own address. |
| `PLAINTEXT_QUOTA_MB` | How much each account may store: items and attachments in the vaults it created (with each vault's current roster and manifest), the share links and messages it and its agents sent, and any keyring past 256 KiB. Writes past it are refused, while reading, deleting and removing people from vaults keep working; a deleted item's attachments are freed about a week later. Unset means unlimited. |
| `PLAINTEXT_TRIAL_DAYS` | For a paid hosted service: every account after the first starts on a trial plan this many days long (at least 1). Once a plan lapses, the account is read-only until it's renewed, though reading, exporting and deleting items for good still work. The admin sets plans with `plaintext user plan` (`PUT /v1/users/{name}/plan`). Set `PLAINTEXT_QUOTA_MB` too, since it is what paid plans (and trials, without `PLAINTEXT_TRIAL_QUOTA_MB`) may store. |
| `PLAINTEXT_TRIAL_QUOTA_MB` | How much an account on its trial may store, say 1024 when paid plans get more. It stays the limit for the whole trial, even after subscribing; the first paid invoice lifts it to `PLAINTEXT_QUOTA_MB`. Unset means the trial gets `PLAINTEXT_QUOTA_MB` too. |
| `PLAINTEXT_PURGE_SINCE` | For a paid hosted service whose terms allow it: the time (seconds since 1970) by which every app people use warns that an account read-only for 12 months with no sign-in may be deleted. Every ten minutes the server then deletes the accounts whose plan lapsed 12 months ago or more, with no sign-in since by them or their agents, counting from this time at the earliest, as `plaintext account delete` would, with the vaults nobody else uses. It keeps any account whose deletion would take a vault from the others (the only owner of a vault others use, or a vault nobody else has room for), as well as the admin's and disabled ones, and logs only how many it deleted and kept (lines starting `purge:`), besides the usual `stripe:` lines for a deleted account's subscription. An account that ever paid through Stripe is first emailed, 60 days ahead, at the address its checkout took (`PLAINTEXT_MAILGUN_*` below); without them, such accounts are never deleted. Unset, nothing is ever deleted. |
| `PLAINTEXT_MAILGUN_API_KEY`, `PLAINTEXT_MAILGUN_DOMAIN` | For Plaintext Cloud only, since the email names it, links its terms and has replies go to its support address. A Mailgun API key and sending domain (Mailgun's US region): with `PLAINTEXT_PURGE_SINCE` and `PLAINTEXT_STRIPE_API_KEY`, the server emails a Stripe customer's account 60 days before deleting it, from `plaintext@` that domain, to the address Stripe's checkout took (read back from Stripe, never stored). |
| `PLAINTEXT_STRIPE_WEBHOOK_SECRET` | Stripe's webhook signing secret. With it, `POST /v1/billing/stripe` takes the `checkout.session.completed`, `checkout.session.async_payment_succeeded` and `invoice.paid` events and keeps paying accounts' plans going (send `checkout.session.async_payment_failed` too, to have a failed slow payment logged). The checkout link carries the account id as `client_reference_id`. Needs `PLAINTEXT_STRIPE_PRICES` too. What it can't sort out itself it logs (lines starting `stripe:`) for you to do in Stripe. |
| `PLAINTEXT_STRIPE_PRICES` | The Stripe price ids the plan is sold under, comma-separated (say, monthly and yearly). Only paid invoices for these extend a plan, so other products on the same Stripe account don't. |
| `PLAINTEXT_STRIPE_API_KEY` | A restricted Stripe API key with Subscriptions: write (and Checkout Sessions: write, for `PLAINTEXT_STRIPE_SUCCESS_URL`, or read, for the email before `PLAINTEXT_PURGE_SINCE` deletes an account). With it, deleting or disabling an account cancels its subscription in Stripe (the one its checkout started), and so does a new checkout for the account (the one it replaces, which may still be retrying a failed renewal); without it, or if Stripe fails, the server logs the customer for you to cancel by hand. Checkouts from before the server recorded subscriptions have none, so those are logged too. Besides Mailgun (`PLAINTEXT_MAILGUN_*`) and a bucket (`PLAINTEXT_S3_*`), it's the server's only outgoing connection. |
| `PLAINTEXT_STRIPE_SUCCESS_URL` | Instead of `PLAINTEXT_CHECKOUT_URL`: the server makes a Stripe Checkout Session for each person it offers one to, selling the first of `PLAINTEXT_STRIPE_PRICES` (an upsell set on that price in Stripe offers, say, yearly instead of monthly), and Stripe sends them to this `https://` page once they've subscribed. Someone still on their trial keeps its free days: Stripe's own trial ends two hours before theirs, so the first charge comes when their trial would have ended (Stripe needs that to be two days away at least, so in a trial's last two days, and once a plan has lapsed, it charges at once). Needs `PLAINTEXT_STRIPE_API_KEY` and `PLAINTEXT_STRIPE_PRICES`. A subscription cancelled during its trial isn't seen by the server, so that account's trial ends as usual. |
| `PLAINTEXT_STRIPE_MANAGED_PAYMENTS` | `1` sells those Checkout Sessions through Stripe's [Managed Payments](https://docs.stripe.com/payments/managed-payments): Stripe is the merchant of record and collects and files sales tax and VAT. Turn it on in the Stripe dashboard first (Settings → Managed Payments) and give the product an eligible tax category, such as SaaS for personal use; whether prices include tax is Stripe's tax setting "Include tax in prices". |
| `PLAINTEXT_STRIPE_PORTAL_URL` | Stripe's customer portal login link (`https://billing.stripe.com/p/login/...`): people paying through Stripe get it as *Manage subscription* in the apps. |
| `PLAINTEXT_TEAMS` | `1` turns on teams: one person pays for other people's plans, per seat through the server's Stripe Checkout Sessions (`PLAINTEXT_STRIPE_SUCCESS_URL`), and chooses who's in the team, without any access to their data. The Stripe webhook needs `invoice.paid` and the checkout events as for plans, plus `customer.subscription.deleted`, and the customer portal must not let people change a subscription's quantity, since seats change through Plaintext (`plaintext team seats`). See DESIGN.md's "Teams". |
| `PLAINTEXT_PLAY_PACKAGE`, `PLAINTEXT_PLAY_PRODUCTS`, `PLAINTEXT_PLAY_SERVICE_ACCOUNT` | Selling the plan through Google Play: the app's package, its subscription product ids (comma-separated), and the JSON key of a Google Cloud service account that Play Console lets view financial data and manage orders and subscriptions. The app then hands purchases to `POST /v1/billing/play`, which reads and acknowledges them with the Play Developer API. |
| `PLAINTEXT_PLAY_RTDN_SECRET` | A random string: point Play's real-time developer notifications (a Pub/Sub push subscription) at `https://<server>/v1/billing/play/rtdn?secret=<it>` so renewals, cancellations, holds and refunds reach the server. |
| `PLAINTEXT_APPLE_BUNDLE_ID`, `PLAINTEXT_APPLE_PRODUCTS` | Selling the plan through the App Store: the app's bundle id and its auto-renewable subscription product ids (comma-separated). The app hands signed transactions to `POST /v1/billing/apple`; set App Store Server Notifications (Version 2) to `https://<server>/v1/billing/apple/notify`. The server checks Apple's signatures itself, so it needs no App Store Connect API key. |
| `PLAINTEXT_STORE_TESTS=1` | Let the stores' free test purchases (Play's license testers, the App Store's sandbox for TestFlight and App Review) pay for a plan. Without it they only tie the subscription, so App Review still sees its purchase go through. Keep it off on a server people pay on. |
| `PLAINTEXT_CHECKOUT_URL` | Where people pay for a plan, an `https://` address such as a Stripe Payment Link. People (never agents) on a trial or whose plan has lapsed get it in `GET /v1/account` with `client_reference_id` (their id in hex) added, and `plaintext account plan` prints it. The apps offer it only when it's a Stripe Checkout or Payment Link page on Stripe's own host (`buy.stripe.com`, `checkout.stripe.com`), not a custom domain, and the server warns at startup when it isn't. |
| `PLAINTEXT_NOTICE`, `PLAINTEXT_NOTICE_URL` | A notice for people (never agents), such as a coming change to your terms: plain text of up to 4000 bytes (`\n` starts a new line), and an optional plain `https://` address to read more (no `@`, `\` or characters that need escaping, or the server won't start). `GET /v1/account` carries it until the person dismisses it on any device, and every app shows it until then, said to be from your server. Rewording it shows it again to everyone. For a change to your terms, see DESIGN.md "Notices". |
| `PLAINTEXT_WEB=1` | Serve the web app at `/app/` on this server too, the same files getplaintext.org/app/ serves. It needs an `https://` address (or localhost). People who use that copy trust your server with the code that sees their password, so turn it on only where they already trust whoever runs the machine; the copy at getplaintext.org works with your server without it (DESIGN.md, "The web app"). |
| `PLAINTEXT_WEB_ORIGINS` | Other origins you serve the web app from, comma-separated, such as `https://app.example.com`, where people pick your server under *Another server*. The server always lets `https://getplaintext.org` call it, and these too. Each is exactly what a browser sends, lowercase `scheme://host[:port]` with no path; the server won't start with anything else. |
| `PLAINTEXT_S3_BUCKET`, `PLAINTEXT_S3_REGION`, `PLAINTEXT_S3_ENDPOINT`, `PLAINTEXT_S3_ACCESS_KEY_ID`, `PLAINTEXT_S3_SECRET_ACCESS_KEY` | Keep attachments in an S3-compatible bucket instead of the database, as Plaintext Cloud does. The bucket and keys are required; the region defaults to `us-east-1`. `PLAINTEXT_S3_ENDPOINT` is for anything but Amazon S3, as `scheme://host[:port]` (Cloudflare R2 with region `auto`, Backblaze B2, MinIO), addressed as `endpoint/bucket/key`. The server only ever puts, gets and deletes objects, so the key needs nothing more on that bucket. Files already in the database stay readable there until `move-files-to-s3` (below) moves them. Once any file is in the bucket, the server won't start without these settings. |
| `PLAINTEXT_ADDR`, `PLAINTEXT_DB` | Listen address (`0.0.0.0:8080`) and database path (`plaintext.db`, or `/data/plaintext.db` in the image). |

Share links open on a static page at getplaintext.org that decrypts in the browser; your server never sees the key. To use your own domain for that too, host a copy of `docs/s/` anywhere except the vault server itself and set `PLAINTEXT_LINK_PAGE=https://your.page/s/`. Keep the trailing `/`, since the page loads its files from next to itself.

### Backups

Back up the `plaintext` volume. Copying a live SQLite database file by file can catch it halfway through a write, so the server also writes a consistent copy of itself to `/data/backup/plaintext.db` when it starts and every hour after that, replacing the previous copy in one step. Every backup of the volume therefore holds a whole database that is at most an hour old, even if the live files in it don't match.

To restore, stop the server first and keep it stopped until the copy is in place, because a running server would overwrite the good copy with one of the restored live files. Put the volume back from your backup, then replace the live database with the copy and delete the live write-ahead log next to it, since SQLite would otherwise replay the old log onto the restored file:

```sh
docker stop plaintext
# restore the plaintext volume from your backup here
docker run --rm -v plaintext:/data busybox sh -c 'rm -f /data/plaintext.db-wal /data/plaintext.db-shm && cp /data/backup/plaintext.db /data/plaintext.db && chown -R 65532:65532 /data'
docker start plaintext
```

### Attachments in a bucket

To move a server's attachments to a bucket, set `PLAINTEXT_S3_*` and restart it, then run the one-shot move next to it, with the same settings, while it keeps serving. It moves the files one at a time, and run again it carries on where it stopped:

```sh
docker exec plaintext /plaintext-server move-files-to-s3
```

If it says files are still in the database, the server itself is still storing them there: restart it with the settings, then run the move again. Once any file is in the bucket, don't go back to a server image from before buckets: it would serve those files empty. And never point two databases at one bucket (a restored backup you're trying out, a staging copy): a copy deletes objects the other still uses, such as a file deleted in the copy or an upload under way when its backup was taken. Give such a copy a bucket of its own.

The database file keeps its size afterwards, though SQLite reuses the room inside it (the hourly copy in `/data/backup` is compact already). To shrink it, stop the server and, with about the database's size free on the disk, run `docker run --rm -v plaintext:/data alpine sh -c 'apk add -q sqlite && sqlite3 /data/plaintext.db VACUUM; chown -R 65532:65532 /data'`.

Back the bucket up with its own versioning, since the volume backup above holds only the database. Turn versioning on, give the server's key only `s3:PutObject`, `s3:GetObject` and `s3:DeleteObject` on the bucket's objects and `s3:ListBucket` on the bucket (without it, Amazon answers a missing object with 403, which the server takes for a storage failure), never `s3:DeleteObjectVersion`, and add a lifecycle rule that expires noncurrent versions, and the delete markers left once they're gone, a few weeks after your oldest database backup could be restored. A deleted or replaced attachment then stays recoverable as an older version for as long as a database backup may still refer to it, and nothing the server's key can do destroys a version early. After restoring a database, restore what it refers to: for each object its `files` rows name that is now missing (a delete marker on top), delete that marker with an admin key. Objects uploaded after that backup was taken are then referenced by nothing; delete them, or leave them be. Older versions are billed like any other object but count against no quota, so keep that window short: someone who uploads and deletes files over and over stores far more than their quota for as long as it lasts. A store without versioning, such as Cloudflare R2, needs another way to back the bucket up.

## The command line

```sh
curl -fsSL https://getplaintext.org/install | sh   # macOS and Linux, or: brew install backmeupplz/tap/plaintext, yay -S plaintext-bin
plaintext signup --server https://vault.example.com --username alice
plaintext add GitHub --username alice --generate --url https://github.com
plaintext get github
plaintext vault create Family && plaintext vault share Family bob --role writer
plaintext import 1pux ~/Downloads/export.1pux    # also: bitwarden, cxf, csv
```

You can have accounts on several servers, such as your family's and a work one. Each `signup` or `signin` adds an account and makes it the default. `signup` also saves a login for the new account in its Account vault, holding the password and Secret Key, like 1Password's own account item (the Account vault is never shared, so Personal can be), but keep the Secret Key outside the vault too, since a copy inside can't open it. `plaintext account ls` lists them, `plaintext account use NAME` switches, and `--account alice@vault.example.com` (or `PLAINTEXT_ACCOUNT`) picks one for a single command. `plaintext account delete` deletes the account from its server for good, after asking for your password and username; vaults you share stay with the others.

Windows builds are on the releases page, and so, from 0.1.6, are `.deb` and `.rpm` packages for Linux (amd64 and arm64). On Debian, Ubuntu and Fedora you can also add [our apt or dnf repository](#linux-repositories) and then `sudo apt install plaintext` or `sudo dnf install plaintext`, so it updates with the rest of the system. `cargo install --locked --path cli` builds it from source, and so does `nix profile install github:backmeupplz/plaintext` (append `/v<version>` for a release, from v0.1.6). Your Secret Key and unlocked session live in the OS keychain (macOS Keychain, Windows Credential Manager, Linux Secret Service). On machines without a keychain, `PLAINTEXT_KEYCHAIN=file` keeps them in 0600 files instead.

- **Per terminal.** Unlocking lasts 12 hours, and on macOS and Linux only in the terminal you unlocked in, like `sudo`. A command with no terminal, such as a script, a background job, or anything an AI tool runs, can't use it and should use an agent key. On Windows the session is shared by all of your user's programs for now.
- **Locking.** `plaintext lock` ends the session on the server too (except a security key's, which stays with the key, and the desktop app's, below).
- **Through the desktop app.** On Windows, with the Plaintext app installed, `plaintext pair` pairs the CLI with it once: both show the same code, and you choose Pair in the app. After that, `plaintext unlock` (or any command) in a new terminal asks the app, which asks Windows Hello naming the CLI and hands over its session of your account. The CLI keeps it for 12 hours like its own, but locking only forgets it, since it's the app's: it lasts as long as the app's session. `plaintext pair --remove` unpairs, or remove the CLI in the app's Settings.
- **Security keys.** On a computer that's already signed in, `plaintext key add NAME` sets up the FIDO2 security key plugged in, such as a YubiKey. The key needs a FIDO2 PIN, so a touch alone never unlocks (on a key with a fingerprint reader, an enrolled finger does); for a YubiKey, `ykman fido access change-pin` sets one. Adding asks for your password once, the PIN and three touches. After that, `plaintext unlock` (or any command) in a new terminal asks for the key's PIN and a touch instead of your password. `plaintext key ls` lists the keys and `plaintext key remove NAME` removes one. Losing a key costs nothing, because your password still unlocks, and a new device still needs your password and Secret Key. This works on macOS, Windows and Linux; building from source on Linux needs libudev and pkg-config (`libudev-dev pkg-config` on Debian and Ubuntu, `libudev-zero-dev pkgconf` on Alpine; Arch already has both). On Windows, Windows asks for the PIN in a window of its own, adding takes two touches, unlocking is the PIN there and a single touch (in a console window, such as Windows Terminal; not from a script, or a terminal without a console like older Git Bash, which use the password), and the key must be able to require its PIN for every use (credProtect; a YubiKey 5 from firmware 5.2 can). On Linux your user needs access to `/dev/hidraw*`: systemd gives it to whoever is logged in at the computer, and `libfido2` (on Arch) adds udev rules for other setups.
- **A security key to sign in.** `plaintext signin-key add NAME` makes the key plugged in one that signing in to your account on a new device needs, on top of your password and Secret Key, so a stolen password and Secret Key aren't enough. The Android app adds one too, held to the phone or plugged in (Settings → your account → *Add a security key*), and so does the web app where your server serves it (`PLAINTEXT_WEB=1`). The iPhone, iPad and Mac apps add one on Plaintext Cloud, held to the device or plugged in, and the iPhone and Mac apps on any server, held to the phone or plugged in. It asks for your password, the key's PIN if it has one, and two touches, and shows 10 recovery codes once: keep them apart from your keys. Each device that asks the key itself asks once and then remembers, until your password is changed on another device, you sign that device out from another one while it's signed in (`plaintext sessions --end`), or it goes 90 days without signing in. The CLI asks the key itself (macOS, Windows and Linux, as above), and so do the browser extension and the apps (held to the phone or plugged in; the iPad app only on Plaintext Cloud). Elsewhere, or when you pick it instead, sign-in opens a page on your server that asks the key in the browser (it needs https). Only approve there a sign-in you just started yourself: someone holding your password and Secret Key could send you that page's link. Because of that, a sign-in approved on the page isn't remembered, and it can't change your keys, recovery codes or password, or delete your account: do that from a device that signed in with the key itself or a recovery code. If you approved one by mistake, change your password there, which signs out every other device, and check your vaults' members and your agents. `plaintext signin-key direct-only on` turns the page off for your account, so only a device asking the key itself (the CLI, the extension and the apps) or a recovery code can sign in (an iPad then needs a recovery code, except on Plaintext Cloud). `plaintext signin-key ls` lists the keys, `remove NAME` removes one (removing the last turns the requirement off), and `codes` replaces the recovery codes. Encryption doesn't change: the key guards who gets a session, never the vault keys. A key set to want its PIN for every use (alwaysUv) asks for it when signing in too. DESIGN.md's "Where security keys work" lists what each app and system does with a key, and how each part is tested.
- **Hidden notes.** `add`/`edit --conceal-notes` hides an item's notes until revealed, so `get` prints them only with `--reveal` (`--json` leaves them out, earlier versions' too), while `get ITEM --field notes` asks for them outright; `--no-conceal-notes` shows them as usual again.
- **Secrets stay out of arguments.** `--password`, `--totp` and `--concealed LABEL` (without `=value`) ask for the secret, or, when stdin is piped, read one line each in that order. An empty answer to `--totp` removes the one-time code. Other users of the computer can see arguments. `plaintext` refuses plain `http://` except on your own machine and private networks.

## Agents

Agents get their own accounts, owned by a person, with access to only the vaults you give them:

```sh
plaintext agent create deploy-bot --vault Infra --role reader --expires 30d   # prints a ptk_… key once
```

On the agent's machine, secrets are used without being printed:

```sh
export PLAINTEXT_SERVER=https://vault.example.com PLAINTEXT_AGENT_KEY=ptk_…
DATABASE_URL="pt://Infra/Prod DB/password" plaintext run -- ./migrate
plaintext inject -i config.tpl -o config.yml       # {{ pt://Infra/Prod DB/password }}
```

Agents (and people) can make crypto wallets inside the vault, so the key never passes through a shell, a file or a model. `plaintext wallet new --chain evm --vault Infra --purpose "Base deployer"` makes a 24-word recovery phrase from the OS's random source, derives the keys on the chain's usual path and saves them as a Crypto Wallet item, printing only the addresses and its `pt://` reference. `plaintext wallet chains` lists the 20 chains (EVM, which covers Ethereum and every EVM chain, Bitcoin, Solana, TON, Tron, Litecoin, Dogecoin, Cosmos and more), and `plaintext wallet address ITEM --chain sol` shows the same phrase's address on another chain. Read the phrase or a key afterwards like any secret: `plaintext get`, or `plaintext run` to hand it to a command. The MCP server's `create_wallet` does the same for a model. DESIGN.md's "Crypto wallets" has the chains, paths and libraries.

`plaintext mcp` is a Model Context Protocol server for AI agents, and it runs only with an agent key (`PLAINTEXT_SERVER` and `PLAINTEXT_AGENT_KEY`), never with your own session. It can search items and read their non-secret fields (passwords, hidden fields, keys, card numbers and notes come back as `pt://` references), run commands with secrets injected (scrubbed from the output), save new logins with generated passwords, make crypto wallets whose keys it never sees, and ask the owner for access. It doesn't hand secret values to the model unless `PLAINTEXT_MCP_REVEAL=1`, which keeps them out of transcripts by accident; a model that runs commands can still reach anything in the vaults its agent account can read, so give agents only the vaults they need. Every agent read is in the vault's audit log (`plaintext vault audit Infra`). To add it to Claude Code:

```sh
claude mcp add plaintext -e PLAINTEXT_SERVER=https://vault.example.com -e PLAINTEXT_AGENT_KEY=ptk_… -- plaintext mcp
```

Claude Desktop (`claude_desktop_config.json`) and Cursor (`~/.cursor/mcp.json`) take the same server under `mcpServers`: `{"plaintext": {"command": "plaintext", "args": ["mcp"], "env": {"PLAINTEXT_SERVER": "https://vault.example.com", "PLAINTEXT_AGENT_KEY": "ptk_…"}}}`. Use the full path to `plaintext` if the app doesn't see your shell's PATH. The server is in the official MCP Registry as `org.getplaintext/plaintext`, and releases after 0.1.8 also carry `plaintext-mcp.mcpb`, an MCP bundle with the command line for every platform, which Claude Desktop installs in one go, asking for the server and the agent key. Started without an agent key, `plaintext mcp` still lists its tools, and every call answers with how to set one. `packaging/mcp` has the bundle's manifest and the registry entry, which the release workflow publishes.

## Linux desktop app

`linux/` is the GTK4 + libadwaita app: onboarding, unlock with your password, fingerprint (fprintd) or face (Howdy), several accounts, every kind of item, the generator, one-time codes and attachments, sharing (new vaults, renaming, sharing them with roles and expiry, verifying people, sending items, share links, invites), the Inbox and agents, in three panes that fold up on narrow windows. From 0.1.6, every [release](https://github.com/backmeupplz/plaintext/releases) carries it as a `.deb`, an `.rpm`, an AppImage and a tarball, all in the signed `SHA256SUMS` like the rest, and the AUR has it too.

<a id="linux-repositories"></a>On Debian, Ubuntu and Fedora, add our apt or dnf repository once, and the app (`plaintext-desktop`, amd64) and the command line (`plaintext`, amd64 and arm64) then install and update like any other package. They live in the package registry on git.borodutch.com, where the code is, and are signed with that registry's own keys (apt: `6523 8A5F A59E D3A3 5CB5 ED2E AC8A F201 7E16 4AAF`, dnf: `1B2F D137 76AE D721 60D2 30B5 0E8F 3580 98D6 B4E4`). These are not the release key that signs `SHA256SUMS`.

- **Debian 13, Ubuntu 24.04 and later:**
  ```sh
  sudo curl -fsSLo /etc/apt/keyrings/plaintext.asc https://git.borodutch.com/api/packages/backmeupplz/debian/repository.key
  echo "deb [signed-by=/etc/apt/keyrings/plaintext.asc] https://git.borodutch.com/api/packages/backmeupplz/debian stable main" | sudo tee /etc/apt/sources.list.d/plaintext.list
  sudo apt update && sudo apt install plaintext-desktop
  ```
- **Fedora 40 and later:**
  ```sh
  sudo tee /etc/yum.repos.d/plaintext.repo <<'REPO'
  [plaintext]
  name=Plaintext
  baseurl=https://git.borodutch.com/api/packages/backmeupplz/rpm
  enabled=1
  repo_gpgcheck=1
  gpgcheck=0
  gpgkey=https://git.borodutch.com/api/packages/backmeupplz/rpm/repository.key
  REPO
  sudo dnf install plaintext-desktop
  ```
- **Fedora Copr** (Fedora 43 and later; the command line also on RHEL, AlmaLinux and Rocky Linux 8 and later), built by Copr from the release's signed files (`packaging/rpm`):
  ```sh
  sudo dnf copr enable borodutch/plaintext
  sudo dnf install plaintext-desktop
  ```
- **Without the repository:** `sudo apt install ./plaintext-desktop-<version>-amd64.deb` or `sudo dnf install ./plaintext-desktop-<version>-x86_64.rpm` with a file from the release
- **Arch:** `yay -S plaintext-desktop-bin` (and `yay -S plaintext-bin` for the `plaintext` command line)
- **Nix:** `nix run github:backmeupplz/plaintext#plaintext-desktop` builds it from source
- **Anywhere else:** the AppImage carries GTK and libadwaita with it (glibc 2.39 or later), and the tarball is a `usr/` tree for systems that have GTK 4.14 and libadwaita 1.5.
- **Flatpak:** `linux/packaging/flatpak/build.sh` builds a bundle from source that runs on Flathub's GNOME runtime (`flatpak install --user plaintext-linux-<version>-x86_64.flatpak`). Releases don't carry it yet, since our CI runners can't run Flatpak's sandbox. Inside the sandbox, the CLI can't pair with the app, the browser extension can't unlock through it, and face unlock isn't there; the other packages have all three.

Test builds come out between releases as `apps-*` prereleases, and the AUR package follows them too (they aren't in a signed `SHA256SUMS`). `linux/packaging/build.sh` makes the tarball and the AppImage, and `packaging/linux-packages.sh` the `.deb` and `.rpm` packages. On a release, `.forgejo/workflows/release.yml` also uploads the `.deb` and `.rpm` packages to the apt and dnf repositories (`packaging/forgejo-packages.sh`). The Flatpak isn't on Flathub, which takes no manifests written with AI. Build it with GTK 4.14 and libadwaita 1.5 or later (`gtk4 libadwaita` on Arch, `libgtk-4-dev libadwaita-1-dev libdbus-1-dev` on Debian and Ubuntu):

```sh
cd linux && cargo build --release && ./target/release/plaintext-desktop
```

To unlock with your face through [Howdy](https://github.com/boltgolt/howdy), add Howdy to your system's polkit prompts (its `pam_howdy.so` line in `/etc/pam.d/polkit-1`, or in `common-auth` or `system-auth`, which it includes), install the app's polkit action once (the AUR, .deb and .rpm packages already have), then turn *Unlock with face* on in Settings:

```sh
sudo install -Dm644 linux/com.borodutch.Plaintext.policy /usr/share/polkit-1/actions/com.borodutch.Plaintext.policy
```

The lock screen then shows your desktop's authentication prompt while Howdy looks for your face. With polkit 127 or later, Howdy needs camera access in the prompt's helper service: the AUR `howdy` package adds it, elsewhere see [boltgolt/howdy#1077](https://github.com/boltgolt/howdy/issues/1077).

Shortcuts follow the Mac app with Ctrl: Ctrl+F search, Ctrl+N new item, Ctrl+E edit, Ctrl+C copies the selected item's password (unless text is selected), Ctrl+Shift+C its username, Ctrl+Alt+C its one-time code, Ctrl+I opens the Inbox, Ctrl+S saves in the editor, Ctrl+L locks, F5 syncs, Ctrl+, opens Settings.

## Develop

```sh
cargo test                      # core, client end-to-end over HTTP, importers
python3 tools/kat.py            # independent check of the crypto vectors (argon2-cffi, cryptography, pynacl, dilithium-py)
wasm/build.sh                   # rebuild the share-link viewer into docs/s/ (CI checks it matches)
```

The share-link viewer at `getplaintext.org/s/` is `docs/s/`: a static page that decrypts with the core compiled to WebAssembly. Edit its source in `viewer/`, then run `wasm/build.sh`, which writes `docs/s/` afresh with every file but the page and its icon under a name carrying its content's hash, so a cache never pairs a page with another deploy's files. It builds the bytes linux/amd64 builds (natively there and on Apple-silicon Macs like CI's, in Docker elsewhere), so the committed `.wasm` matches byte for byte.

Releases: bump `version` in Cargo.toml (and Cargo.lock with it), merge, wait until the merge commit shows on github.com (the release job needs the tag on the GitHub mirror, and a push right after the merge can be rejected), then publish the release with `tea release create --repo backmeupplz/plaintext --tag vX.Y.Z --title vX.Y.Z`. `.forgejo/workflows/release.yml` builds every platform, attaches the files with SHA256SUMS and its signature to that release and to the GitHub one, updates the Homebrew tap and pushes the image to GHCR. The signature is an SSH signature by the release key, whose private half is the repo secret `RELEASE_SIGNING_KEY` and whose public half is `ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIN/TcFdPnP6bWhdxrnNt1Ef2hEAmCgB+kRyGWOmpZqQC` (the `key=` line in `docs/install`, which the installer, the Homebrew job and the Docker job all check it against).

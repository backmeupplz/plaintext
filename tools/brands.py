#!/usr/bin/env python3
"""Builds client/brands/brands.json, the built-in brand logos items show (UI.md "Icons"), and its LICENSE.md.

    npm pack simple-icons @fortawesome/fontawesome-free   # unpack each into its own folder
    python3 -I tools/brands.py <simple-icons/package> <fontawesome-free/package>

Each brand: the logo's SVG path, its brand color, the sites it's matched by (a host or any host under it) and the
words that match it anywhere in an item's title. A title that's exactly the brand's name matches too, so a brand
whose name is a common word ("Slack", "Signal") gets no words and matches only by site or by that whole title.
Every word is screened against the system dictionary and the EFF word list; one found there must be in WORD_OK.
"""

import json
import os
import re
import sys

# 'si:<slug>' is Simple Icons (CC0 unless its data says otherwise); 'fa:<name>:<color>:<title>' is Font Awesome
# Free's brand set (CC BY 4.0), for brands that left Simple Icons.
BRANDS = [
    # Big accounts
    ("si:google", "google.com google.*", "google"),
    ("si:gmail", "mail.google.com gmail.com googlemail.com", "gmail"),
    ("si:googledrive", "drive.google.com", "google drive"),
    ("si:googlecloud", "cloud.google.com", "google cloud,gcp"),
    ("si:googleplay", "play.google.com", "google play"),
    ("si:googlegemini", "gemini.google.com", "google gemini"),
    ("si:youtube", "youtube.com youtu.be", "youtube"),
    ("si:apple", "apple.com", "apple id,apple account"),
    ("si:icloud", "icloud.com", "icloud"),
    ("si:appstore", "appstoreconnect.apple.com", "app store connect,appstoreconnect"),
    ("fa:microsoft:0078D4:Microsoft", "microsoft.com live.com microsoftonline.com outlook.com hotmail.com office.com", "microsoft,hotmail"),
    ("fa:xbox:107C10:Xbox", "xbox.com", "xbox"),
    ("fa:linkedin:0A66C2:LinkedIn", "linkedin.com", "linkedin"),
    ("fa:slack:4A154B:Slack", "slack.com", ""),
    ("fa:amazon:FF9900:Amazon", "amazon.com amazon.de amazon.co.uk amazon.fr amazon.it amazon.es amazon.ca amazon.co.jp amazon.in", "amazon"),
    ("fa:aws:232F3E:AWS", "aws.amazon.com aws.com amazonaws.com", "aws,amazon web services"),
    ("fa:yahoo:6001D2:Yahoo", "yahoo.com", "yahoo"),
    ("fa:yandex:FC3F1D:Yandex", "yandex.ru yandex.com ya.ru", "yandex"),
    # AI
    ("fa:openai:000000:OpenAI", "openai.com chatgpt.com", "openai,chatgpt"),
    ("si:anthropic", "anthropic.com", "anthropic"),
    ("si:claude", "claude.ai claude.com", ""),
    ("si:perplexity", "perplexity.ai", "perplexity"),
    ("si:mistralai", "mistral.ai", "mistral"),
    ("si:deepseek", "deepseek.com", "deepseek"),
    ("si:huggingface", "huggingface.co", "hugging face,huggingface"),
    ("si:openrouter", "openrouter.ai", "openrouter"),
    ("si:replicate", "replicate.com", ""),
    ("si:ollama", "ollama.com", "ollama"),
    ("si:cursor", "cursor.com cursor.sh", ""),
    # Social and messaging
    ("si:facebook", "facebook.com fb.com", "facebook"),
    ("si:instagram", "instagram.com", "instagram"),
    ("si:threads", "threads.net threads.com", ""),
    ("si:x", "x.com twitter.com", "twitter"),
    ("si:reddit", "reddit.com", "reddit"),
    ("si:tiktok", "tiktok.com", "tiktok"),
    ("si:snapchat", "snapchat.com", "snapchat"),
    ("si:pinterest", "pinterest.com", "pinterest"),
    ("si:tumblr", "tumblr.com", "tumblr"),
    ("si:mastodon", "mastodon.social joinmastodon.org", "mastodon"),
    ("si:bluesky", "bsky.app bsky.social", "bluesky,bsky"),
    ("si:farcaster", "farcaster.xyz warpcast.com", "farcaster,warpcast"),
    ("si:discord", "discord.com discord.gg discordapp.com", "discord"),
    ("si:telegram", "telegram.org t.me telegram.me", "telegram"),
    ("si:whatsapp", "whatsapp.com", "whatsapp"),
    ("si:signal", "signal.org", ""),
    ("si:threema", "threema.ch", "threema"),
    ("si:element", "element.io app.element.io", ""),
    ("si:viber", "viber.com", "viber"),
    ("si:wechat", "wechat.com", "wechat"),
    ("si:vk", "vk.com vk.ru", "vk,vkontakte"),
    ("si:twitch", "twitch.tv", "twitch"),
    ("si:quora", "quora.com", "quora"),
    ("si:medium", "medium.com", ""),
    ("si:substack", "substack.com", "substack"),
    ("si:patreon", "patreon.com", "patreon"),
    ("si:kofi", "ko-fi.com", "ko fi,kofi"),
    ("si:buymeacoffee", "buymeacoffee.com", "buymeacoffee,buy me a coffee"),
    ("si:tinder", "tinder.com", "tinder"),
    # Developers and hosting
    ("si:github", "github.com", "github"),
    ("si:gitlab", "gitlab.com", "gitlab"),
    ("si:bitbucket", "bitbucket.org", "bitbucket"),
    ("si:codeberg", "codeberg.org", "codeberg"),
    ("si:forgejo", "forgejo.org", "forgejo"),
    ("si:gitea", "gitea.com gitea.io", "gitea"),
    ("si:npm", "npmjs.com", "npm,npmjs"),
    ("si:pypi", "pypi.org", "pypi"),
    ("si:rubygems", "rubygems.org", "rubygems"),
    ("si:docker", "docker.com docker.io", "docker,dockerhub"),
    ("si:jetbrains", "jetbrains.com", "jetbrains"),
    ("si:atlassian", "atlassian.com atlassian.net", "atlassian"),
    ("si:jira", "jira.com", "jira"),
    ("si:confluence", "", "confluence"),
    ("si:trello", "trello.com", "trello"),
    ("si:stackoverflow", "stackoverflow.com", "stackoverflow,stack overflow"),
    ("si:postman", "postman.com getpostman.com", "postman"),
    ("si:linear", "linear.app", ""),
    ("si:expo", "expo.dev expo.io", ""),
    ("si:vercel", "vercel.com", "vercel"),
    ("si:netlify", "netlify.com netlify.app", "netlify"),
    ("si:cloudflare", "cloudflare.com", "cloudflare"),
    ("si:digitalocean", "digitalocean.com", "digitalocean,digital ocean"),
    ("si:hetzner", "hetzner.com hetzner.cloud hetzner.de", "hetzner"),
    ("si:vultr", "vultr.com", "vultr"),
    ("si:ovh", "ovh.com ovhcloud.com ovh.net", "ovh,ovhcloud"),
    ("si:scaleway", "scaleway.com", "scaleway"),
    ("si:flydotio", "fly.io", "fly io,flyio"),
    ("si:railway", "railway.app railway.com", ""),
    ("si:supabase", "supabase.com supabase.co", "supabase"),
    ("si:firebase", "firebase.google.com", "firebase"),
    ("si:sentry", "sentry.io", ""),
    ("si:datadog", "datadoghq.com", "datadog"),
    ("si:grafana", "grafana.com grafana.net", "grafana"),
    ("si:posthog", "posthog.com", "posthog"),
    ("si:tailscale", "tailscale.com", "tailscale"),
    ("si:backblaze", "backblaze.com", "backblaze"),
    ("si:namecheap", "namecheap.com", "namecheap"),
    ("si:godaddy", "godaddy.com", "godaddy"),
    ("si:porkbun", "porkbun.com", "porkbun"),
    ("si:gandi", "gandi.net", "gandi"),
    ("si:namesilo", "namesilo.com", "namesilo"),
    ("si:archlinux", "archlinux.org", "archlinux,arch linux,aur"),
    ("si:ubuntu", "ubuntu.com launchpad.net", "ubuntu"),
    ("si:debian", "debian.org", "debian"),
    ("si:nixos", "nixos.org", "nixos"),
    ("si:kaggle", "kaggle.com", "kaggle"),
    ("si:leetcode", "leetcode.com", "leetcode"),
    ("si:replit", "replit.com", "replit"),
    ("si:hackerone", "hackerone.com", "hackerone"),
    # Self-hosting
    ("si:audiobookshelf", "audiobookshelf.org", "audiobookshelf"),
    ("si:jellyfin", "jellyfin.org", "jellyfin"),
    ("si:plex", "plex.tv", "plex"),
    ("si:nextcloud", "nextcloud.com", "nextcloud"),
    ("si:synology", "synology.com quickconnect.to", "synology"),
    ("si:truenas", "truenas.com", "truenas"),
    ("si:unraid", "unraid.net", "unraid"),
    ("si:proxmox", "proxmox.com", "proxmox"),
    ("si:homeassistant", "home-assistant.io nabucasa.com", "home assistant,homeassistant"),
    ("si:pihole", "pi-hole.net", "pihole,pi hole"),
    ("si:portainer", "portainer.io", "portainer"),
    ("si:immich", "immich.app", "immich"),
    ("si:paperlessngx", "docs.paperless-ngx.com", "paperless ngx"),
    ("si:vaultwarden", "", "vaultwarden"),
    # Passwords, mail and VPNs
    ("si:bitwarden", "bitwarden.com", "bitwarden"),
    ("si:1password", "1password.com", "1password"),
    ("si:lastpass", "lastpass.com", "lastpass"),
    ("si:keepassxc", "keepassxc.org", "keepassxc,keepass"),
    ("si:protonmail", "proton.me protonmail.com", "protonmail,proton mail"),
    ("si:protonvpn", "protonvpn.com", "protonvpn,proton vpn"),
    ("si:mullvad", "mullvad.net", "mullvad"),
    ("si:nordvpn", "nordvpn.com nordaccount.com", "nordvpn"),
    ("si:expressvpn", "expressvpn.com", "expressvpn"),
    ("si:tuta", "tuta.com tutanota.com", "tutanota"),
    ("si:zoho", "zoho.com zoho.eu", "zoho"),
    # Work
    ("si:dropbox", "dropbox.com", "dropbox"),
    ("si:box", "box.com", ""),
    ("si:mega", "mega.nz mega.io", ""),
    ("si:notion", "notion.so notion.com", ""),
    ("si:obsidian", "obsidian.md", ""),
    ("si:todoist", "todoist.com", "todoist"),
    ("si:ticktick", "ticktick.com", "ticktick"),
    ("si:raycast", "raycast.com", "raycast"),
    ("si:figma", "figma.com", "figma"),
    ("si:miro", "miro.com", "miro"),
    ("si:asana", "asana.com", "asana"),
    ("si:clickup", "clickup.com", "clickup"),
    ("si:airtable", "airtable.com", "airtable"),
    ("si:evernote", "evernote.com", "evernote"),
    ("si:loom", "loom.com", ""),
    ("si:calendly", "calendly.com", "calendly"),
    ("si:zapier", "zapier.com", "zapier"),
    ("si:ifttt", "ifttt.com", "ifttt"),
    ("si:zoom", "zoom.us zoom.com", ""),
    ("si:mailchimp", "mailchimp.com", "mailchimp"),
    ("si:mailgun", "mailgun.com", "mailgun"),
    ("si:resend", "resend.com", ""),
    ("si:brevo", "brevo.com", "brevo,sendinblue"),
    ("si:dribbble", "dribbble.com", "dribbble"),
    ("si:behance", "behance.net", "behance"),
    ("si:unsplash", "unsplash.com", "unsplash"),
    ("si:grammarly", "grammarly.com", "grammarly"),
    ("si:deepl", "deepl.com", "deepl"),
    ("si:udemy", "udemy.com", "udemy"),
    ("si:coursera", "coursera.org", "coursera"),
    ("si:duolingo", "duolingo.com", "duolingo"),
    ("si:wordpress", "wordpress.com wordpress.org", "wordpress"),
    ("si:squarespace", "squarespace.com", "squarespace"),
    ("si:wix", "wix.com", ""),
    ("si:ghost", "ghost.org", ""),
    ("si:shopify", "shopify.com myshopify.com", "shopify"),
    # Money
    ("si:paypal", "paypal.com paypal.me", "paypal"),
    ("si:stripe", "stripe.com", ""),
    ("si:paddle", "paddle.com", ""),
    ("si:lemonsqueezy", "lemonsqueezy.com", "lemonsqueezy,lemon squeezy"),
    ("si:wise", "wise.com transferwise.com", "transferwise"),
    ("si:revolut", "revolut.com", "revolut"),
    ("si:n26", "n26.com", "n26"),
    ("si:monzo", "monzo.com", "monzo"),
    ("si:bunq", "bunq.com", "bunq"),
    ("si:starlingbank", "starlingbank.com", "starling bank"),
    ("si:nubank", "nubank.com.br", "nubank"),
    ("si:klarna", "klarna.com", "klarna"),
    ("si:venmo", "venmo.com", "venmo"),
    ("si:cashapp", "cash.app", "cash app,cashapp"),
    ("si:payoneer", "payoneer.com", "payoneer"),
    ("si:robinhood", "robinhood.com", "robinhood"),
    ("si:chase", "chase.com", ""),
    ("si:bankofamerica", "bankofamerica.com", "bank of america"),
    ("si:wellsfargo", "wellsfargo.com", "wells fargo"),
    ("si:hsbc", "hsbc.com hsbc.co.uk", "hsbc"),
    ("si:barclays", "barclays.co.uk barclays.com", "barclays"),
    ("si:deutschebank", "deutsche-bank.de db.com", "deutsche bank"),
    ("si:americanexpress", "americanexpress.com", "american express,amex"),
    ("si:visa", "visa.com", ""),
    ("si:mastercard", "mastercard.com", "mastercard"),
    ("si:discover", "discover.com", ""),
    ("si:dinersclub", "dinersclub.com", "diners club"),
    ("si:jcb", "global.jcb", ""),
    ("si:alipay", "alipay.com", "alipay"),
    ("si:mercadopago", "mercadopago.com", "mercado pago,mercadopago"),
    ("si:tradingview", "tradingview.com", "tradingview"),
    # Crypto
    ("si:coinbase", "coinbase.com", "coinbase"),
    ("si:binance", "binance.com", "binance"),
    ("si:okx", "okx.com", "okx"),
    ("si:kucoin", "kucoin.com", "kucoin"),
    ("si:trezor", "trezor.io", "trezor"),
    ("si:opensea", "opensea.io", "opensea"),
    ("si:coinmarketcap", "coinmarketcap.com", "coinmarketcap"),
    ("si:solana", "solana.com", "solana"),
    ("si:ethereum", "ethereum.org", "ethereum"),
    ("si:bitcoin", "bitcoin.org", "bitcoin"),
    # Shopping, travel and going out
    ("si:ebay", "ebay.com ebay.de ebay.co.uk", "ebay"),
    ("si:etsy", "etsy.com", "etsy"),
    ("si:aliexpress", "aliexpress.com aliexpress.ru", "aliexpress"),
    ("si:ikea", "ikea.com", "ikea"),
    ("si:rakuten", "rakuten.com rakuten.co.jp", "rakuten"),
    ("si:airbnb", "airbnb.com", "airbnb"),
    ("si:bookingdotcom", "booking.com", "booking com"),
    ("si:expedia", "expedia.com", "expedia"),
    ("si:tripadvisor", "tripadvisor.com", "tripadvisor"),
    ("si:hotelsdotcom", "hotels.com", "hotels com"),
    ("si:trivago", "trivago.com", "trivago"),
    ("si:ryanair", "ryanair.com", "ryanair"),
    ("si:lufthansa", "lufthansa.com", "lufthansa"),
    ("si:emirates", "emirates.com", ""),
    ("si:qatarairways", "qatarairways.com", "qatar airways"),
    ("si:turkishairlines", "turkishairlines.com", "turkish airlines"),
    ("si:uber", "uber.com", ""),
    ("si:ubereats", "ubereats.com", "uber eats,ubereats"),
    ("si:lyft", "lyft.com", "lyft"),
    ("si:doordash", "doordash.com", "doordash"),
    ("si:deliveroo", "deliveroo.com deliveroo.co.uk", "deliveroo"),
    ("si:glovo", "glovoapp.com", "glovo"),
    ("si:yelp", "yelp.com", "yelp"),
    ("si:strava", "strava.com", "strava"),
    ("si:garmin", "garmin.com", "garmin"),
    ("si:fitbit", "fitbit.com", "fitbit"),
    # Entertainment
    ("si:netflix", "netflix.com", "netflix"),
    ("si:spotify", "spotify.com", "spotify"),
    ("si:crunchyroll", "crunchyroll.com", "crunchyroll"),
    ("si:deezer", "deezer.com", "deezer"),
    ("si:tidal", "tidal.com", ""),
    ("si:soundcloud", "soundcloud.com", "soundcloud"),
    ("si:lastdotfm", "last.fm", "last fm,lastfm"),
    ("si:audible", "audible.com audible.co.uk audible.de", ""),
    ("si:goodreads", "goodreads.com", "goodreads"),
    ("si:steam", "steampowered.com steamcommunity.com", "steampowered"),
    ("si:epicgames", "epicgames.com", "epic games,epicgames"),
    ("si:playstation", "playstation.com sony.com", "playstation,psn"),
    ("si:battledotnet", "battle.net blizzard.com", "battle net,battlenet"),
    ("si:ubisoft", "ubisoft.com", "ubisoft"),
    ("si:ea", "ea.com", ""),
    ("si:gogdotcom", "gog.com", "gog"),
    ("si:itchdotio", "itch.io", "itch io"),
    ("si:humblebundle", "humblebundle.com", "humble bundle"),
    ("si:riotgames", "riotgames.com", "riot games"),
    ("si:roblox", "roblox.com", "roblox"),
]

# Logos known by their own colors, drawn on white in place of the one-color path, in its 24 x 24 box: Google's G
# (as Google's Sign in with Google branding guidelines give it), which in one color reads as a monogram.
LAYERS = {
    "google": [
        ("EA4335", "M12 4.75c1.77 0 3.355 0.61 4.605 1.8l3.425-3.425C17.95 1.19 15.235 0 12 0 7.31 0 3.255 2.69 1.28 6.61l3.99 3.095C6.215 6.86 8.87 4.75 12 4.75z"),
        ("4285F4", "M23.49 12.275c0-0.785-0.075-1.545-0.19-2.275H12v4.51h6.47c-0.29 1.48-1.13 2.74-2.39 3.59l3.865 3c2.255-2.09 3.545-5.18 3.545-8.825z"),
        ("FBBC05", "M5.265 14.295c-0.24-0.725-0.38-1.495-0.38-2.295s0.135-1.57 0.38-2.295l-3.99-3.095C0.46 8.23 0 10.06 0 12c0 1.94 0.46 3.77 1.28 5.39l3.985-3.095z"),
        ("34A853", "M12 24c3.24 0 5.965-1.065 7.945-2.905l-3.865-3c-1.075 0.725-2.46 1.15-4.08 1.15-3.13 0-5.785-2.11-6.735-4.955l-3.99 3.095C3.255 21.31 7.31 24 12 24z"),
    ],
}

# Dictionary words that are, in a password manager's titles, nearly always the brand.
WORD_OK = {"google", "telegram", "anthropic", "amazon", "discord", "perplexity", "mistral", "proton",
           "twitter", "docker", "twitch", "postman", "confluence", "yahoo", "patreon", "zoho",
           "plex", "ubuntu", "debian", "trello", "behance", "bitcoin", "ethereum", "venmo", "mastodon", "deliveroo",
           "glovo", "lyft", "strava", "garmin", "fitbit", "deezer", "soundcloud", "netflix", "spotify", "ikea", "aws",
           "asana", "miro", "jira", "gog", "psn", "vk", "ovh", "npm", "gcp", "amex", "hsbc", "okx", "n26", "aur",
           "yandex", "tinder", "klarna", "binance", "solana", "expedia", "etsy", "ebay", "yelp", "rakuten", "monzo",
           "bunq", "trezor", "gitea", "viber", "lastpass", "immich", "unraid", "nextcloud", "jellyfin", "keepass",
           "xbox", "facebook", "dropbox", "ticktick", "grafana", "vercel", "netlify", "hetzner", "vultr", "scaleway", "datadog", "tailscale", "namecheap", "zapier"}


def words_of(text):
    return re.findall(r"[a-z0-9]+", text.lower())


def main(si_dir, fa_dir):
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    si = {x["slug"]: x for x in json.load(open(os.path.join(si_dir, "data", "simple-icons.json")))}
    common = {w.strip().lower() for w in open("/usr/share/dict/words")}
    common |= {l.split("\t")[-1].strip() for l in open(os.path.join(root, "core", "src", "eff_words.txt"))}
    out, credits, seen = [], [], {}
    for src, domains, words in BRANDS:
        kind, rest = src.split(":", 1)
        if kind == "si":
            icon = si[rest]
            lic = icon.get("license", {}).get("type", "CC0-1.0")
            # Custom brand terms can't be shipped on a license's say-so.
            assert lic in ("CC0-1.0", "MIT", "CC-BY-4.0", "CC-BY-SA-3.0", "CC-BY-SA-4.0"), (rest, lic)
            svg = open(os.path.join(si_dir, "icons", rest + ".svg")).read()
            slug, title, color = rest, icon["title"], icon["hex"]
            if lic != "CC0-1.0":
                credits.append(f"- {title}: Simple Icons, {lic}, from {icon['source']}")
        else:
            name, color, title = rest.split(":")
            svg = open(os.path.join(fa_dir, "svgs", "brands", name + ".svg")).read()
            slug = "fa-" + name
            credits.append(f"- {title}: Font Awesome Free {fa_version(fa_dir)} by Fonticons, Inc., CC BY 4.0")
        w, h = [float(v) for v in re.search(r'viewBox="0 0 ([\d.]+) ([\d.]+)"', svg).groups()]
        paths = re.findall(r'<path[^>]* d="([^"]+)"', svg)
        assert len(paths) == 1, slug
        ws = [" ".join(words_of(x)) for x in words.split(",") if x.strip()]
        for x in ws:
            assert " " in x or x not in common or x in WORD_OK, f"{slug}: '{x}' is a common word"
        for key in [d for d in domains.split()] + ["w:" + x for x in ws]:
            assert key not in seen, f"{key} is both {seen[key]} and {slug}"
            seen[key] = slug
        b = {"slug": slug, "title": title, "color": color.upper(), "w": w, "h": h, "path": paths[0]}
        if slug in LAYERS:
            assert (w, h) == (24, 24), slug
            b["layers"] = [{"color": c, "path": d} for c, d in LAYERS[slug]]
            credits.append(f"- {title}, in its own colors: from Google's Sign in with Google branding guidelines")
        out.append({**b, "sites": domains.split(), "words": ws})
    with open(os.path.join(root, "client", "brands", "brands.json"), "w") as f:
        json.dump(out, f, separators=(",", ":"))
        f.write("\n")
    with open(os.path.join(root, "client", "brands", "LICENSE.md"), "w") as f:
        f.write(LICENSE.format(si=si_version(si_dir), credits="\n".join(credits)))
    print(f"{len(out)} brands, {os.path.getsize(os.path.join(root, 'client', 'brands', 'brands.json'))} bytes")


def si_version(d):
    return json.load(open(os.path.join(d, "package.json")))["version"]


def fa_version(d):
    return json.load(open(os.path.join(d, "package.json")))["version"]


LICENSE = """# Brand logos

Plaintext shows these logos on items so a list of logins is quicker to scan. Every logo is a trademark of its
owner; showing it doesn't mean the brand endorses Plaintext or is connected with it.

Most come from [Simple Icons](https://simpleicons.org) {si}, released under CC0 1.0 Universal
(https://creativecommons.org/publicdomain/zero/1.0/). The ones below come under other licenses, with their credit:

{credits}

Font Awesome Free's icons are licensed under CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/), as
https://fontawesome.com/license/free says. The Simple Icons logos credited above are under the licenses named
there (https://creativecommons.org/licenses/by/4.0/, https://creativecommons.org/licenses/by-sa/3.0/,
https://creativecommons.org/licenses/by-sa/4.0/, https://opensource.org/license/mit). Plaintext ships each one
unchanged.
"""

if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])

# Packaging

Most of this folder builds release files and feeds package managers from `.forgejo/workflows/release.yml`. The rest
puts the server in self-hosting dashboards. Those packages hold placeholders (`@VERSION@`, `@DIGEST@`,
`@CLOUDRON_DIGEST@`, `@SHA256_AMD64@`, `@SHA256_ARM64@`, `@DATE@`) that `selfhost.sh` fills in for a release.

| Folder | Dashboard | How it gets there |
|---|---|---|
| `umbrel/` | Umbrel community app store `plaintext` (Umbrel's own store takes no new apps for now) | release.yml writes it to backmeupplz/plaintext-apps; people add that repository under *Community App Stores* |
| `unraid/` | Unraid Community Applications | the template sits in backmeupplz/plaintext-apps, which is submitted once at ca.unraid.net/submit |
| `cloudron/` | Cloudron community app | release.yml pushes `ghcr.io/backmeupplz/plaintext-server:<version>-cloudron` (`cloudron/image.sh`) and adds the version to backmeupplz/plaintext-apps' `CloudronVersions.json` (`cloudron/versions.py`) |
| `casaos/` | CasaOS and ZimaOS app store | a pull request to IceWhaleTech/CasaOS-AppStore (`Apps/Plaintext`, with two screenshots from `linux/packaging/screenshots`; the first was #1228); later versions need a pull request each |
| `truenas/` | TrueNAS community apps | a pull request to truenas/apps (`ix-dev/community/plaintext`, first #6941, merged and listed); their bot bumps the image afterwards |
| `yunohost/` | YunoHost app catalog | release.yml writes it to backmeupplz/plaintext_ynh, which a pull request adds to YunoHost/apps' `apps.toml` (#3764 was turned down for now as too young, so until it is resubmitted people install it by URL: `yunohost app install https://github.com/backmeupplz/plaintext_ynh`) |

Each needs the address clients use in `PLAINTEXT_URL`: Umbrel and Cloudron know it, YunoHost has the app's domain,
and the others ask for it with the device's usual name as the default. Umbrel's data folder belongs to uid 1000,
TrueNAS chowns its dataset to the app's user and Cloudron's `start.sh` its `/app/data`; CasaOS and Unraid make the
folder as root, so their server runs as root in its otherwise empty container.

To render one release by hand: `packaging/selfhost.sh 0.1.8 sha256:<index digest> sha256:<cloudron digest> SHA256SUMS out`.

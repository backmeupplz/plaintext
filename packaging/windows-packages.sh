#!/bin/sh
# Fills the Windows package managers' files in packaging/ for a release into OUT, which .forgejo/workflows/release.yml
# then publishes. Each PATH is a channel's folder (winget, scoop, chocolatey; all three if none is named) or a file or
# folder inside one, such as scoop/plaintext.json:
#   packaging/windows-packages.sh 0.1.8 OUT [PATH...]
# The command line's sum comes from the release's SHA256SUMS once its signature checks out (packaging/verify.sh). The
# app's zip isn't in those sums: it is built on a Windows PC and attached to the release by hand, so its sum is the
# file's own, fetched only when a PATH needs it, and WAIT_MINUTES (default 0) waits that long for it to show up.
set -eu
version=$1
mkdir -p "$2"
out=$(cd "$2" && pwd)
shift 2
[ $# -gt 0 ] || set -- winget scoop chocolatey
case "$version" in '' | *[!0-9.]*) echo "not a release version: $version" >&2; exit 1 ;; esac
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
for p in "$@"; do [ -e "$p" ] || { echo "no packaging/$p" >&2; exit 1; }; done
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
gh=https://github.com/backmeupplz/plaintext/releases/download/v$version
curl -fsSL --retry 5 -o "$tmp/SHA256SUMS" "$gh/SHA256SUMS"
curl -fsSL --retry 5 -o "$tmp/SHA256SUMS.sig" "$gh/SHA256SUMS.sig"
./verify.sh "$tmp/SHA256SUMS" >&2
cli=$(awk '$2 == "plaintext-x86_64-pc-windows-gnu.zip" { print $1 }' "$tmp/SHA256SUMS" | grep -Ex '[0-9a-f]{64}')
app=
if grep -rqF @APP_SHA256@ "$@"; then
  url=https://git.borodutch.com/backmeupplz/plaintext/releases/download/v$version/plaintext-windows-$version.zip
  i=0
  until curl -fsSL --retry 5 -o "$tmp/app.zip" "$url"; do
    i=$((i + 1))
    [ "$i" -le "${WAIT_MINUTES:-0}" ] || { echo "$url isn't there: attach the app's zip to the release, then run this again" >&2; exit 1; }
    sleep 60
  done
  app=$(sha256sum "$tmp/app.zip" | cut -d' ' -f1)
fi
for f in $(find "$@" -type f ! -name '*.sh'); do # no spaces in these names
  mkdir -p "$out/$(dirname "$f")"
  sed -e "s/@VERSION@/$version/g" -e "s/@CLI_SHA256@/$cli/g" -e "s/@APP_SHA256@/$app/g" "$f" > "$out/$f"
done

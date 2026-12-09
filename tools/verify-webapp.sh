#!/bin/sh
# Checks that a copy of the web app serves exactly the files this checkout's docs/app/SHA256SUMS lists, byte for
# byte: getplaintext.org/app/ by default, or a self-hosted server's /app/ (DESIGN "The web app"). Check out the
# commit you mean to trust first; wasm/build.sh web rebuilds docs/app from source, and CI fails if it differs.
#   tools/verify-webapp.sh [https://vault.example/app/]
set -eu
url=${1:-https://getplaintext.org/app/}
url=${url%/}
cd "$(dirname "$0")/../docs/app"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
while read -r _ f; do
  mkdir -p "$tmp/$(dirname "$f")"
  # A query string past any cache in between (GitHub's own CDN ignores it, so the names' hashes do the rest).
  curl -fsS --compressed -H 'Cache-Control: no-cache' -o "$tmp/$f" "$url/$f?verify=$$" || { echo "$url/$f didn't download" >&2; exit 1; }
done <SHA256SUMS
cp SHA256SUMS "$tmp/"
cd "$tmp"
sha256sum -c --quiet SHA256SUMS || { echo "$url doesn't serve what this checkout's docs/app/SHA256SUMS lists" >&2; exit 1; }
echo "$url serves this checkout's docs/app, byte for byte ($(wc -l <SHA256SUMS | tr -d ' ') files)"

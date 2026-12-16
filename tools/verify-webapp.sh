#!/bin/sh
# Checks that getplaintext.org serves exactly this checkout's docs/, byte for byte: the web app (each file
# docs/app/SHA256SUMS lists, and /app/ itself), and every other file on the origin, since any page there could read
# what the app keeps (the landing page, the share-link viewer, the installer with the release key; DESIGN "The web
# app"). Given a self-hosted server's /app/, it checks only the web app there. Check out the commit you mean to trust
# first; wasm/build.sh web rebuilds docs/app from source, and CI fails if it differs. A scheduled job in
# backmeupplz/ops makes the same check against main every night.
# A self-hosted server can serve files besides these, which can't be listed from outside; the page loads only the ones
# it names, whose bytes are checked here.
#   tools/verify-webapp.sh [https://vault.example/app/]
set -eu
docs=$(cd "$(dirname "$0")/../docs" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
bad=0 n=0
check() { # URL FILE: what URL serves is FILE, byte for byte
  n=$((n + 1))
  # A query string past any cache in between (GitHub's own CDN ignores it, so the names' hashes do the rest).
  if ! curl -fsS --compressed --connect-timeout 10 --max-time 120 --retry 2 -H 'Cache-Control: no-cache' -o "$tmp/got" "$1?verify=$$"; then
    echo "$1 didn't download" >&2; bad=1
  elif ! cmp -s "$tmp/got" "$2"; then
    echo "$1 isn't this checkout's docs/${2#"$docs"/}" >&2; bad=1
  fi
}
if [ $# -gt 0 ]; then
  url=${1%/}
  while read -r _ f; do check "$url/$f" "$docs/app/$f"; done <"$docs/app/SHA256SUMS"
  check "$url/" "$docs/app/index.html"
else
  url=https://getplaintext.org
  # what git has under docs/, GitHub Pages' own files aside; each index.html also at its directory's address, which is
  # what links use
  git -C "$docs" -c core.quotePath=false ls-files >"$tmp/all" || { echo "checking the whole site needs a git checkout" >&2; exit 1; }
  grep -vxE 'CNAME|\.nojekyll' "$tmp/all" >"$tmp/files" || true
  while IFS= read -r f; do
    check "$url/$f" "$docs/$f"
    case "$f" in index.html) check "$url/" "$docs/$f" ;; */index.html) check "$url/${f%index.html}" "$docs/$f" ;; esac
  done <"$tmp/files"
fi
[ "$bad" = 0 ] || { echo "$url doesn't serve what this checkout has ($n addresses checked)" >&2; exit 1; }
echo "$url serves this checkout's files, byte for byte ($n addresses)"

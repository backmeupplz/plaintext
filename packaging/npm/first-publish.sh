#!/usr/bin/env bash
# One-time npm setup, run by a human with their own npm login (the account that owns plain-evm). It publishes the given
# release to npm from its signed GitHub files, then trusts .github/workflows/release.yml for every package, so each
# later release publishes by itself through trusted publishing, with no tokens anywhere.
#   npm login && packaging/npm/first-publish.sh 0.1.8
# Give it the newest full release: the version it publishes becomes npm's latest, and release.yml skips npm until then.
# npm asks for the second factor on the publishes and on each `npm trust`. Running it again skips what's done.
set -euo pipefail
version=${1:?usage: packaging/npm/first-publish.sh <newest released version, like 0.1.8>}
here=$(cd "$(dirname "$0")" && pwd)
npm whoami >/dev/null 2>&1 || { echo "run 'npm login' first" >&2; exit 1; }
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

base=https://github.com/backmeupplz/plaintext/releases/download/v$version
mkdir "$tmp/dist"
for f in SHA256SUMS SHA256SUMS.sig plaintext-aarch64-apple-darwin.tar.gz plaintext-x86_64-apple-darwin.tar.gz \
  plaintext-x86_64-unknown-linux-musl.tar.gz plaintext-aarch64-unknown-linux-musl.tar.gz plaintext-x86_64-pc-windows-gnu.zip; do
  curl -fsSL -o "$tmp/dist/$f" "$base/$f"
done
"$here/build.sh" "$version" "$tmp/dist" "$tmp/npm"

for dir in "$tmp"/npm/plaintext-cli-* "$tmp/npm/plaintext-cli"; do
  name=$(basename "$dir")
  npm view "$name@$version" version >/dev/null 2>&1 || npm publish "$dir" --access public
done
for dir in "$tmp"/npm/plaintext-cli-* "$tmp/npm/plaintext-cli"; do
  name=$(basename "$dir")
  trusted=$(npm trust list "$name" 2>/dev/null || true)
  [[ $trusted == *backmeupplz/plaintext* ]] ||
    npm trust github "$name" --repo backmeupplz/plaintext --file release.yml --allow-publish --yes
done
echo "done: npm install -g plaintext-cli"

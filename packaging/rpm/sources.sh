#!/bin/sh
# Puts plaintext.spec for a release, and the release archives it packages, into DIR, once the release's SHA256SUMS
# checks out with the release key (packaging/verify.sh) and the archives with it:
#   packaging/rpm/sources.sh 0.1.8 DIR      or      packaging/rpm/sources.sh latest DIR
# "latest" is GitHub's latest release, which only stops being a draft once all its files are up. Copr runs it through
# .copr/Makefile, and the release workflow for the openSUSE Build Service. Needs curl and ssh-keygen.
set -eu
version=$1
dir=$2
here=$(cd "$(dirname "$0")" && pwd)
repo=https://github.com/backmeupplz/plaintext
if [ "$version" = latest ]; then
  version=$(curl -fsSI --retry 5 "$repo/releases/latest" | sed -n 's|^[Ll]ocation: .*/tag/v\([^[:space:]]*\).*|\1|p')
fi
case "$version" in '' | *[!0-9.]*) echo "not a release version: $version" >&2; exit 1 ;; esac
mkdir -p "$dir"
cd "$dir"
base=$repo/releases/download/v$version
curl -fsSL --retry 5 -o SHA256SUMS "$base/SHA256SUMS"
curl -fsSL --retry 5 -o SHA256SUMS.sig "$base/SHA256SUMS.sig"
"$here/../verify.sh" SHA256SUMS >&2
for f in plaintext-x86_64-unknown-linux-musl.tar.gz plaintext-aarch64-unknown-linux-musl.tar.gz \
  "plaintext-linux-$version-x86_64.tar.gz"; do
  curl -fsSL --retry 5 -o "$f" "$base/$f"
  awk -v f="$f" '$2 == f || $2 == "*" f { print $1 "  " f }' SHA256SUMS | grep -E '^[0-9a-f]{64}  ' | sha256sum -c - >&2
done
rm SHA256SUMS SHA256SUMS.sig
sed -e "s/@VERSION@/$version/g" -e "s/@DATE@/$(LC_ALL=C date -u '+%a %b %d %Y')/" "$here/plaintext.spec" > plaintext.spec

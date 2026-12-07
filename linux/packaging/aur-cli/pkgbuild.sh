#!/bin/sh
# Writes DIR/PKGBUILD, the AUR package plaintext-bin for a release, with the Linux archives' sums taken from the
# release's SHA256SUMS once its signature checks out with the release key (packaging/verify.sh), as the installer does:
#   linux/packaging/aur-cli/pkgbuild.sh 0.1.5 DIR
set -eu
version=$1
dir=$2
case "$version" in '' | *[!0-9.]*) echo "not a release version: $version" >&2; exit 1 ;; esac
here=$(cd "$(dirname "$0")" && pwd)
base=https://github.com/backmeupplz/plaintext/releases/download/v$version
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fsSL --retry 5 -o "$tmp/SHA256SUMS" "$base/SHA256SUMS"
curl -fsSL --retry 5 -o "$tmp/SHA256SUMS.sig" "$base/SHA256SUMS.sig"
"$here/../../../packaging/verify.sh" "$tmp/SHA256SUMS" >&2
sum() { awk -v f="plaintext-$1-unknown-linux-musl.tar.gz" '$2 == f || $2 == "*" f { print $1 }' "$tmp/SHA256SUMS" | grep -Ex '[0-9a-f]{64}'; }
x86_64=$(sum x86_64)
aarch64=$(sum aarch64)
# the license isn't in the signed sums (it's not in the archives); it's the one at the release's tag
curl -fsSL --retry 5 -o "$tmp/LICENSE" "https://raw.githubusercontent.com/backmeupplz/plaintext/v$version/LICENSE"
license=$(sha256sum "$tmp/LICENSE" | cut -d' ' -f1)
mkdir -p "$dir"
sed -e "s/@PKGVER@/$version/" -e "s/@LICENSE_SHA256@/$license/" -e "s/@X86_64_SHA256@/$x86_64/" \
  -e "s/@AARCH64_SHA256@/$aarch64/" "$here/PKGBUILD" > "$dir/PKGBUILD"

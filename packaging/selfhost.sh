#!/bin/sh
# Fills in one release's version, image digest and checksums in the self-hosting stores' packages under packaging/
# (umbrel, unraid, casaos, truenas, cloudron, yunohost), writing each to OUT/<store>. packaging/README.md says where
# each one goes; release.yml pushes the community stores' copies.
#   packaging/selfhost.sh 0.1.8 sha256:<plaintext-server:0.1.8's index digest> sha256:<its -cloudron digest> SHA256SUMS out
set -eu
version=$1 digest=${2#sha256:} cloudron=${3#sha256:} sums=$4 out=$5
sum() { awk -v f="$1" '$2 == f || $2 == "*" f { print $1 }' "$sums"; }
amd64=$(sum plaintext-server-x86_64-unknown-linux-musl.tar.gz)
arm64=$(sum plaintext-server-aarch64-unknown-linux-musl.tar.gz)
{ [ "$(printf '%s\n' "$version" | wc -l)" -eq 1 ] && echo "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$'; } || { echo "not a release version: $version" >&2; exit 1; }
for h in "$digest" "$cloudron" "$amd64" "$arm64"; do
  # Whole-value checks, so a second line can't slip through
  case $h in *[!0-9a-f]*) n=0 ;; *) n=${#h} ;; esac
  [ "$n" -eq 64 ] || { echo "missing or bad digest or checksum: '$h'" >&2; exit 1; }
done
dir=$(dirname "$0")
mkdir -p "$out"
for store in umbrel unraid casaos truenas cloudron yunohost; do
  rm -rf "${out:?}/$store"
  cp -R "$dir/$store" "$out/$store"
done
date=$(date -u +%Y-%m-%d)
find "$out" -type f ! -name '*.png' ! -name '*.svg' | while read -r f; do
  perl -pi -e "s/\@VERSION\@/$version/g; s/\@DIGEST\@/$digest/g; s/\@CLOUDRON_DIGEST\@/$cloudron/g; s/\@SHA256_AMD64\@/$amd64/g; s/\@SHA256_ARM64\@/$arm64/g; s/\@DATE\@/$date/g" "$f"
done
if grep -rnE '@[A-Z0-9_]+@' "$out"; then
  echo "placeholders left over" >&2
  exit 1
fi

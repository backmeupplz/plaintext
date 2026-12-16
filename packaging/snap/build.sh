#!/usr/bin/env bash
# Makes plaintext_<version>_amd64.snap in OUT (packaging/snap/snapcraft.yaml) from a release's files in DIST: the
# command line's plaintext-x86_64-unknown-linux-musl.tar.gz and the app's plaintext-linux-<version>-x86_64.tar.gz.
# Runs where snapcraft can build without LXD, as in its own image (ghcr.io/canonical/snapcraft:8_core24, which the
# release workflow uses).
# Usage: packaging/snap/build.sh 0.1.8 dist out
set -euo pipefail
version=$1
dist=$(cd "$2" && pwd)
mkdir -p "$3"
out=$(cd "$3" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

mkdir "$work/cli" "$work/app"
tar -xzf "$dist/plaintext-x86_64-unknown-linux-musl.tar.gz" -C "$work/cli"
tar -xzf "$dist/plaintext-linux-$version-x86_64.tar.gz" -C "$work/app"
# the snap's icon, as snapcraft.yaml's `icon` puts it in meta/gui (snapcraft finds no icon by name)
sed -i 's|^Icon=.*|Icon=${SNAP}/meta/gui/icon.png|' "$work/app/usr/share/applications/com.borodutch.Plaintext.desktop"
sed "s/@VERSION@/$version/" "$here/snapcraft.yaml" > "$work/snapcraft.yaml"
cd "$work"
snapcraft pack --destructive-mode --output "$out/plaintext_${version}_amd64.snap"

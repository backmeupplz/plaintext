#!/usr/bin/env bash
# Builds the Linux app as a Flatpak bundle, <out dir>/plaintext-linux-<version>-<arch>.flatpak, from the committed
# source (git archive HEAD): its crates are vendored first, so flatpak-builder builds it without network. The GNOME
# runtime and SDK come from Flathub, and so does the runtime for people installing the bundle (it names Flathub).
# Usage: linux/packaging/flatpak/build.sh 0.1.6 dist     (needs git, cargo, flatpak and flatpak-builder)
set -euo pipefail
version=$1
mkdir -p "$2"
out=$(cd "$2" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
id=com.borodutch.Plaintext
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

mkdir "$work/src"
git -C "$repo" archive HEAD | tar -x -C "$work/src"
mkdir "$work/src/.cargo"
cargo vendor --locked --manifest-path "$work/src/linux/Cargo.toml" "$work/src/vendor" > "$work/src/.cargo/config.toml"
sed -i "s|$work/src/||" "$work/src/.cargo/config.toml" # cargo vendor writes the full path; inside the build it's relative
sed -i -e "s/@VERSION@/$version/" -e "s/@DATE@/$(date -u +%F)/" "$work/src/linux/packaging/$id.metainfo.xml"
cp "$here/$id.yml" "$work/"

flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
cd "$work"
flatpak-builder --user --install-deps-from=flathub --disable-rofiles-fuse --force-clean --repo=repo build "$id.yml"
flatpak build-bundle --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo repo \
  "$out/plaintext-linux-$version-$(uname -m).flatpak" "$id"
sha256sum "$out/plaintext-linux-$version-$(uname -m).flatpak"

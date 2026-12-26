#!/usr/bin/env bash
# Makes the Debian source packages for the Launchpad PPA (ppa:borodutch/plaintext), one per Ubuntu release, into OUT:
# plaintext_<version>.orig.tar.gz (`git archive` of $PPA_REF, HEAD unless set), and for each release
# plaintext_<version>-<revision>~<release>1.dsc with its .debian.tar.xz (this folder's debian/, with every crate both
# Cargo.lock files name, since Launchpad builds with no network) and _source.changes, unsigned. Launchpad takes a
# version only once and an orig only with the same bytes, so to fix the packaging of a version it has, run this from
# the fixed branch with PPA_REF=v<version> PPA_REVISION=2 (1 unless set) and the same git and gzip, then sign and
# upload as release.yml's ppa-launchpad does.
# The LTS releases from 24.04 on (add a new one to the list below): 22.04's newest Rust (1.91) is older than Cargo.lock
# needs, and its GTK 4 than the app does.
# Usage: packaging/ppa/source.sh 0.1.8 out [noble resolute]       (needs cargo, dpkg-dev and GNU tar)
set -euo pipefail
version=$1
mkdir -p "$2"
out=$(cd "$2" && pwd)
shift 2
releases=${*:-noble resolute}
revision=${PPA_REVISION:-1}
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
work=$(mktemp -d)
part=$(mktemp -d "$out.XXXXXX") # on the same disk, so the files move from it at once
trap 'rm -rf "$work" "$part"' EXIT
tarflags=(--sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner)

git -C "$root" archive --format=tar --prefix="plaintext-$version/" "${PPA_REF:-HEAD}" | gzip -9n > "$part/plaintext_$version.orig.tar.gz"
# the crates of the lockfiles in the orig, not of this checkout's
tar -xzf "$part/plaintext_$version.orig.tar.gz" -C "$work"
cargo vendor -q --locked --manifest-path "$work/plaintext-$version/Cargo.toml" --sync "$work/plaintext-$version/linux/Cargo.toml" "$work/vendor" > /dev/null
tar "${tarflags[@]}" -C "$work" -cf - vendor | xz -T0 -6 > "$work/vendor.tar.xz"

for release in $releases; do
  src=$work/$release/plaintext-$version
  mkdir -p "$work/$release"
  ln -s "$part/plaintext_$version.orig.tar.gz" "$work/$release/"
  tar -xzf "$part/plaintext_$version.orig.tar.gz" -C "$work/$release"
  cp -R "$here/debian" "$src/debian"
  cp "$work/vendor.tar.xz" "$src/debian/"
  cat > "$src/debian/changelog" <<EOF
plaintext ($version-$revision~${release}1) $release; urgency=medium

  * Plaintext $version: https://github.com/backmeupplz/plaintext/releases/tag/v$version

 -- Nikita Kolmogorov <ubuntu@borodutch.com>  $(date -R)
EOF
  # -sa: every release's upload carries the orig, which Launchpad accepts again as long as its bytes are the same
  (cd "$src" && dpkg-buildpackage -S -sa -d -nc -us -uc > "$work/$release.log" 2>&1) || { cat "$work/$release.log"; exit 1; }
  cp "$work/$release"/plaintext_"$version"-"$revision"~"$release"1{.dsc,.debian.tar.xz,_source.changes,_source.buildinfo} "$part/"
done
# all at once, at the very end: a run cut short leaves none (release.yml)
mv "$part"/* "$out/"
ls -l "$out"

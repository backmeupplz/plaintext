#!/usr/bin/env bash
# Makes a release's .deb and .rpm packages from its Linux archives in DIST, and puts them next to them:
#   plaintext-<version>-<amd64|arm64>.deb, plaintext-<version>-<x86_64|aarch64>.rpm    the command line, from
#                                                    plaintext-<x86_64|aarch64>-unknown-linux-musl.tar.gz
#   plaintext-desktop-<version>-amd64.deb, plaintext-desktop-<version>-x86_64.rpm      the app, from
#                                                    plaintext-linux-<version>-x86_64.tar.gz (linux/packaging/build.sh)
# Every name starts with plaintext-, so the release workflow signs and attaches them with the rest.
# Usage: packaging/linux-packages.sh 0.1.6 dist     (needs nfpm and objdump on PATH)
set -euo pipefail
version=$1
dist=$(cd "$2" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
part=$(mktemp -d "$dist.XXXXXX") # on the same disk, so the files move from it at once
trap 'rm -rf "$work" "$part"' EXIT
export VERSION=$version

package() { # config, nfpm arch, deb arch, rpm arch, name; in the folder with the files
  ARCH=$2 nfpm package -f "$here/nfpm/$1.yaml" -p deb -t "$part/$5-$version-$3.deb"
  ARCH=$2 nfpm package -f "$here/nfpm/$1.yaml" -p rpm -t "$part/$5-$version-$4.rpm"
}

for arch in x86_64 aarch64; do
  mkdir "$work/cli-$arch"
  tar -xzf "$dist/plaintext-$arch-unknown-linux-musl.tar.gz" -C "$work/cli-$arch"
  cp "$here/../LICENSE" "$work/cli-$arch/"
  cd "$work/cli-$arch"
  case $arch in x86_64) package plaintext amd64 amd64 x86_64 plaintext ;; aarch64) package plaintext arm64 arm64 aarch64 plaintext ;; esac
done

mkdir "$work/app"
tar -xzf "$dist/plaintext-linux-$version-x86_64.tar.gz" -C "$work/app"
cd "$work/app"
# the newest glibc symbol the binaries use is the oldest glibc they run on
GLIBC=$(objdump -T usr/bin/* | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -1)
export GLIBC
package plaintext-desktop amd64 amd64 x86_64 plaintext-desktop
(cd "$part" && sha256sum *)
# all at once, at the very end: a run cut short leaves none (release.yml)
mv "$part"/* "$dist/"

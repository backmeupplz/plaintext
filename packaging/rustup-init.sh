#!/bin/sh
# Downloads rustup-init for this machine into DIR and checks it against the SHA-256 pinned here, so release builds
# don't run whatever sh.rustup.rs serves that day. The caller runs DIR/rustup-init (it goes by that name) with the
# toolchain it pins (RUST in release.yml).
# To bump: VERSION from static.rust-lang.org/rustup/release-stable.toml, and each sum from
# static.rust-lang.org/rustup/archive/VERSION/TRIPLE/rustup-init.sha256.
#   packaging/rustup-init.sh "$RUNNER_TEMP"
set -eu
version=1.29.3
case "$(uname -s)/$(uname -m)" in
  Darwin/arm64) triple=aarch64-apple-darwin sum=63752a1919a3a4793173ec70f8f212621a7ce38ba6a246095984482f4de20f9f ;;
  Linux/x86_64) triple=x86_64-unknown-linux-gnu sum=b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55 ;;
  *) echo "no pinned rustup-init for $(uname -s) $(uname -m)" >&2; exit 1 ;;
esac
f=$1/rustup-init
/usr/bin/curl --retry 3 --retry-all-errors --proto '=https' --tlsv1.2 -sSf -o "$f" "https://static.rust-lang.org/rustup/archive/$version/$triple/rustup-init"
got=$( (/usr/bin/shasum -a 256 "$f" 2>/dev/null || sha256sum "$f") | cut -d' ' -f1)
[ "$got" = "$sum" ] || { echo "rustup-init $version for $triple has SHA-256 $got, not $sum" >&2; rm -f "$f"; exit 1; }
chmod +x "$f"

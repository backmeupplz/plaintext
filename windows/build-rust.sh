#!/bin/sh
# Builds plaintext_ffi.dll and plaintext-native-host.exe (the browsers' native-messaging host) for Windows
# (x86_64-pc-windows-gnu, cross-compiled with zig as release.yml builds the CLI) and the DLL's C# bindings into
# windows/Generated, which windows/build.ps1 then builds the app from on Windows.
#   windows/build-rust.sh          release DLL + bindings
#   HOST=1 windows/build-rust.sh   this machine's library instead of the DLL, for windows/test.sh
# Needs: rustup, zig, cargo-zigbuild (`cargo install --locked cargo-zigbuild`). The bindings generator,
# uniffi-bindgen-cs, is installed into target/ on first use. UniFFI 0.33 support is still an open pull request
# upstream (NordSecurity/uniffi-bindgen-cs#198), so it's pinned to that pull request's commit.
set -eu
cd "$(dirname "$0")/.."
BINDGEN_REPO=https://github.com/dennisameling/uniffi-bindgen-cs
BINDGEN_REV=2c6ddb8bb28ff3f5d22b2c9f8ecf7fb71493d551
PATH="$HOME/.cargo/bin:$PATH"
if command -v rustup >/dev/null 2>&1; then PATH="$(dirname "$(rustup which cargo)"):$PATH"; fi
target_dir="${CARGO_TARGET_DIR:-target}"
# One install root per revision, so a new BINDGEN_REV installs anew.
root="$target_dir/uniffi-bindgen-cs-$BINDGEN_REV"
bindgen="$root/bin/uniffi-bindgen-cs"
[ -x "$bindgen" ] || cargo install --locked --quiet --git "$BINDGEN_REPO" --rev "$BINDGEN_REV" uniffi-bindgen-cs --root "$root"

out=windows/Generated
mkdir -p "$out"
# Bindings come from this machine's unstripped dev build: release builds are stripped of the metadata they read.
cargo build --locked -q -p plaintext-ffi --lib
case "$(uname)" in Darwin) host="$target_dir/debug/libplaintext_ffi.dylib" ;; *) host="$target_dir/debug/libplaintext_ffi.so" ;; esac
"$bindgen" --no-format --out-dir "$out" "$host" >/dev/null
if [ "${HOST:-}" = 1 ]; then
  cp "$host" "$out/"
  echo "Built $out/$(basename "$host") and $out/plaintext_ffi.cs"
  exit
fi
rustup target add x86_64-pc-windows-gnu >/dev/null
cargo zigbuild --locked -q --release -p plaintext-ffi --lib -p plaintext-host --bin plaintext-native-host --target x86_64-pc-windows-gnu
cp "$target_dir/x86_64-pc-windows-gnu/release/plaintext_ffi.dll" "$target_dir/x86_64-pc-windows-gnu/release/plaintext-native-host.exe" "$out/"
echo "Built $out/plaintext_ffi.dll, $out/plaintext-native-host.exe and $out/plaintext_ffi.cs"

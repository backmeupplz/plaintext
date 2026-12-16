#!/usr/bin/env bash
# Turns the release's command-line archives into npm packages: plaintext-cli (a node shim that runs the binary) plus one
# plaintext-cli-<os>-<cpu> package per binary, which npm installs only on matching machines (Windows is named windows-x64,
# because npm's spam filter refuses the name win32-x64; its os field is still win32). Every archive must match
# the release's SHA256SUMS, and SHA256SUMS its signature by the release key (packaging/verify.sh), the same checks
# docs/install makes, so a replaced file on the GitHub release never reaches npm.
#   packaging/npm/build.sh <version> <dir with the archives, SHA256SUMS and SHA256SUMS.sig> <out dir>
# then `npm publish` every out/plaintext-cli-* directory first and out/plaintext-cli last.
set -euo pipefail
version=$1
dist=$(cd "$2" && pwd)
out=$3
here=$(cd "$(dirname "$0")" && pwd)

"$here/../verify.sh" "$dist/SHA256SUMS"
# the signed list must be this release's, so an older release's signed files can't go out under a newer version
grep -q " plaintext-linux-$version-x86_64.tar.gz\$" "$dist/SHA256SUMS" || { echo "SHA256SUMS isn't the list of release $version" >&2; exit 1; }
if command -v sha256sum >/dev/null 2>&1; then sum="sha256sum"; else sum="shasum -a 256"; fi

rm -rf "$out"
mkdir -p "$out"
cp -R "$here/plaintext-cli" "$out/plaintext-cli"
cp "$here/../../LICENSE" "$out/plaintext-cli/"
(cd "$out/plaintext-cli" && npm pkg set "version=$version")

for pair in darwin-arm64:aarch64-apple-darwin.tar.gz darwin-x64:x86_64-apple-darwin.tar.gz \
  linux-x64:x86_64-unknown-linux-musl.tar.gz linux-arm64:aarch64-unknown-linux-musl.tar.gz \
  windows-x64:x86_64-pc-windows-gnu.zip; do
  platform=${pair%%:*} file=plaintext-${pair#*:}
  os=${platform%-*} cpu=${platform#*-}
  [ "$os" = windows ] && os=win32
  name=plaintext-cli-$platform
  # compared by hand, like docs/install: a missing line must fail, not pass
  want=$(grep " $file\$" "$dist/SHA256SUMS" | cut -d' ' -f1 || true)
  got=$($sum "$dist/$file" | cut -d' ' -f1)
  [ -n "$want" ] && [ "$want" = "$got" ] || { echo "$file doesn't match the release's SHA256SUMS" >&2; exit 1; }
  mkdir -p "$out/$name/bin"
  case $file in
    *.zip) unzip -q "$dist/$file" plaintext.exe -d "$out/$name/bin" ;;
    *) tar -xzf "$dist/$file" -C "$out/$name/bin" plaintext ;;
  esac
  cp "$here/../../LICENSE" "$out/$name/"
  cat > "$out/$name/package.json" <<JSON
{
  "name": "$name",
  "version": "$version",
  "description": "The $platform binary of plaintext-cli (https://getplaintext.org)",
  "repository": { "type": "git", "url": "git+https://github.com/backmeupplz/plaintext.git" },
  "license": "MIT",
  "os": ["$os"],
  "cpu": ["$cpu"],
  "preferUnplugged": true
}
JSON
  (cd "$out/plaintext-cli" && npm pkg set "optionalDependencies.$name=$version")
done

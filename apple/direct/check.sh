#!/bin/sh
# check.sh <entitlements plist> <profile>: macOS kills an app at launch whose restricted entitlements its profile doesn't
# grant, while codesign, the notary service and Gatekeeper all pass it. Each restricted key, and each group.* app group,
# must be in the profile. apple/release.sh --direct runs it on what it signed; apple.yml on the entitlements files.
set -eu
granted=$(mktemp)
trap 'rm -f "$granted"' EXIT
security cms -D -i "$2" | plutil -extract Entitlements xml1 -o "$granted" -
for k in $(sed -En 's/.*<key>(com\.apple\.developer\.[^<]*|keychain-access-groups|com\.apple\.security\.application-groups|com\.apple\.application-identifier)<\/key>.*/\1/p' "$1") \
  $(sed -En 's/.*<string>(group\.[^<]*)<\/string>.*/\1/p' "$1"); do
  grep -Eq "<(key|string)>$k</(key|string)>" "$granted" ||
    { echo "$1: its Developer ID profile ($2) doesn't grant $k: make new profiles (apple/direct/README.md)" >&2; exit 1; }
done

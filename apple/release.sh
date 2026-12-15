#!/bin/sh
# Test builds of the iPhone/iPad and Mac app from the current checkout, signed in Apple's cloud with the
# App Store Connect API key, so the app group and the shared keychain group work (apple/TESTING.md says how
# to install them):
#   apple/release.sh           development builds: apple/build/release/ios/Plaintext.ipa for the team's registered
#                              iPhones and iPads, and apple/build/release/mac/Plaintext.app for its registered Macs.
#                              (The key may not sign Developer ID builds, which would run on any Mac: --direct does.)
#   apple/release.sh --upload  also uploads both builds to App Store Connect for TestFlight, from main only.
#                              Only on Nikita's word. The upload may stall if the app record has no version for
#                              that platform yet (as Plain Wallet's did).
#   apple/release.sh --direct  the Mac app for downloading outside the App Store: apple/build/release/plaintext-macos.dmg,
#                              signed with the team's Developer ID certificate and the Developer ID profiles in
#                              apple/direct/, notarized with the API key and stapled. It is compiled with DIRECT, so it
#                              sells plans through the server's checkout instead of StoreKit (Purchases.swift). The
#                              certificate is ~/.config/apple-devid/devid.p12, its password in p12.pass there (the
#                              release workflow writes both from its secrets); codesign finds Apple's Developer ID G2
#                              intermediate only on the keychain search list (a runner's is System.keychain alone).
#                              The profiles work until the certificate expires (2028-01-03); apple/direct/README.md
#                              says how to make new ones. RUST_BUILT=1 skips the Rust build, for a caller that ran
#                              apple/build-rust.sh with the Mac targets before putting the certificate on disk.
# The build number is the commit count of HEAD, which only grows on main; the version is Cargo.toml's (or VERSION).
# ASC_KEY_ID, ASC_ISSUER_ID and ASC_KEY_PATH (absolute) pick another API key. Needs rustup with the Apple targets.
set -eu
cd "$(dirname "$0")/.."
case "${1:-}" in
  --upload) upload=1 direct= ;;
  --direct) upload= direct=1 ;;
  "") upload= direct= ;;
  *) echo "usage: apple/release.sh [--upload | --direct]" >&2; exit 2 ;;
esac
key_id=${ASC_KEY_ID:-3FT23S9NSM}
issuer=${ASC_ISSUER_ID:-a18f42ff-6c44-410c-badf-50b11de8dbb8}
key=${ASC_KEY_PATH:-$HOME/.appstoreconnect/private_keys/AuthKey_$key_id.p8}
[ -r "$key" ] || { echo "No App Store Connect API key at $key" >&2; exit 1; }
team=ACWP4F58HZ
# A branch's commit count can pass main's later one, and App Store Connect refuses a build number twice.
[ -z "$upload" ] || git merge-base --is-ancestor HEAD origin/main ||
  { echo "--upload builds only from main (HEAD must be on origin/main)" >&2; exit 1; }
[ -z "$upload" ] || [ -z "$(git status --porcelain)" ] || { echo "--upload needs a clean checkout" >&2; exit 1; }
build=$(git rev-list --count HEAD)
# The version is the workspace's (Cargo.toml), whatever the Xcode project says. VERSION=x.y.z overrides it for an
# Apple-only release ahead of the others (the next full release then needs a later one for the App Store).
version=${VERSION:-$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)}
[ -n "$version" ] || { echo "No version in Cargo.toml's [workspace.package]" >&2; exit 1; }
out=$PWD/apple/build/release
log=$out/xcodebuild.log
rm -rf "$out"
mkdir -p "$out"

# Release libraries for every slice (the Mac's for --direct), whatever PROFILE or TARGETS the caller has set.
if [ -n "$direct" ]; then
  [ -n "${RUST_BUILT:-}" ] || TARGETS="aarch64-apple-darwin x86_64-apple-darwin" PROFILE=release sh apple/build-rust.sh
  for a in arm64 x86_64; do # (lipo's -verify_arch refuses more than one architecture)
    lipo -archs apple/build/plaintext-native-host | grep -qw $a ||
      { echo "apple/build-rust.sh didn't build the Mac's $a slice (TARGETS)" >&2; exit 1; }
  done
else
  env -u TARGETS PROFILE=release sh apple/build-rust.sh
fi

# What signs: ad hoc, for the cloud signing to replace, or for --direct the Developer ID identity from a throwaway
# keychain, for good.
ident=- signopts=
if [ -n "$direct" ]; then
  kc=$out/devid.keychain-db
  security create-keychain -p "" "$kc"
  trap 'security delete-keychain "$kc" 2>/dev/null || true' EXIT
  security set-keychain-settings "$kc" # no auto-lock
  security unlock-keychain -p "" "$kc"
  security import ~/.config/apple-devid/devid.p12 -k "$kc" -P "$(cat ~/.config/apple-devid/p12.pass)" -T /usr/bin/codesign >/dev/null
  security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "" "$kc" >/dev/null
  ident=$(security find-identity -v -p codesigning "$kc" | awk '/Developer ID Application/ {print $2; exit}')
  [ -n "$ident" ] || {
    security find-identity -p codesigning "$kc" >&2 # the reason, such as CSSMERR_TP_NOT_TRUSTED
    echo "No valid Developer ID Application identity: expired, or Apple's Developer ID G2 intermediate isn't on the" \
      "keychain search list. Install it once: curl -fsSO https://www.apple.com/certificateauthority/DeveloperIDG2CA.cer &&" \
      "sudo security add-certificates -k /Library/Keychains/System.keychain DeveloperIDG2CA.cer" >&2
    exit 1
  }
  signopts="--keychain $kc --timestamp"
fi

# xcodebuild reads every environment variable as a build setting: give it a clean one (as apple.yml does).
x() {
  env -i HOME="${home:-$HOME}" PATH=/usr/bin:/bin:/usr/sbin:/sbin TMPDIR="${TMPDIR:-/tmp}" xcodebuild "$@" >>"$log" 2>&1 ||
    { tail -40 "$log" >&2; echo "xcodebuild failed, full log: $log" >&2; exit 1; }
}
# archive <platform> <name> <entitlements> <application-identifier key> [codesign options]: an unsigned archive,
# signed ad hoc with the app's identity and entitlements, which the export keeps when it signs the app for real
# in the cloud.
archive() {
  x archive -project apple/Plaintext.xcodeproj -scheme Plaintext -configuration Release \
    -destination "generic/platform=$1" -archivePath "$out/$2.xcarchive" \
    CODE_SIGNING_ALLOWED=NO DEVELOPMENT_TEAM=$team CURRENT_PROJECT_VERSION="$build" MARKETING_VERSION="$version" \
    ${direct:+SWIFT_ACTIVE_COMPILATION_CONDITIONS=DIRECT}
  app=$out/$2.xcarchive/Products/Applications/Plaintext.app
  plugins=$app/PlugIns
  [ "$1" = iOS ] || plugins=$app/Contents/PlugIns
  # The extensions first (inside out), each with its own identity and entitlements.
  sign "$plugins/PlaintextAutoFill.appex" "$2-autofill" "$([ "$1" = iOS ] && echo AutoFill-iOS || echo AutoFill).entitlements" "$4" .autofill "${5:-}"
  [ ! -d "$plugins/PlaintextSafari.appex" ] || sign "$plugins/PlaintextSafari.appex" "$2-safari" Safari.entitlements "$4" .safari "${5:-}"
  # The browsers' native-messaging host: a sandbox of its own (a browser starts it), no App ID or profile.
  if [ "$1" = macOS ]; then
    host=$app/Contents/MacOS/plaintext-native-host
    [ -f "$host" ] || { echo "The Mac app has no plaintext-native-host (apple/build-rust.sh builds it)" >&2; exit 1; }
    codesign -f -s "$ident" $signopts ${5:-} --identifier com.borodutch.plaintext.native-host --entitlements apple/Host.entitlements "$host"
  fi
  sign "$app" "$2" "$3" "$4" "" "${5:-}"
}
# sign <bundle> <name> <entitlements> <application-identifier key> <bundle id suffix> [codesign options]
sign() {
  sed "s/\$(AppIdentifierPrefix)/$team./" "apple/$3" >"$out/$2.entitlements"
  /usr/libexec/PlistBuddy -c "Add :$4 string $team.com.borodutch.plaintext$5" \
    -c "Add :com.apple.developer.team-identifier string $team" "$out/$2.entitlements" >/dev/null
  [ -z "$direct" ] || cp "apple/direct/$2.provisionprofile" "$1/Contents/embedded.provisionprofile"
  codesign -f -s "$ident" $signopts ${6:-} --entitlements "$out/$2.entitlements" "$1"
}
# export_archive <name> <method>: `debugging` exports to $out/<name>, any other method uploads.
export_archive() {
  if [ "$2" = debugging ]; then set -- "$1" "$2" export "$out/$1"; else set -- "$1" "$2" upload "$out/$1-upload"; fi
  cat >"$out/$1-$2.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>method</key><string>$2</string>
  <key>destination</key><string>$3</string>
  <key>teamID</key><string>$team</string>
  <key>signingStyle</key><string>automatic</string>
  <key>manageAppVersionAndBuildNumber</key><false/>
</dict></plist>
EOF
  # The export signs with an identity from the keychains when it finds one, and a locked keychain fails it
  # (errSecInternalComponent). An empty home folder gives it no keychains, so it signs in the cloud.
  mkdir -p "$out/home"
  (
    home=$out/home
    x -exportArchive -archivePath "$out/$1.xcarchive" -exportOptionsPlist "$out/$1-$2.plist" -exportPath "$4" \
      -allowProvisioningUpdates -authenticationKeyPath "$key" -authenticationKeyID "$key_id" -authenticationKeyIssuerID "$issuer"
  )
}

# check_profiles <embedded profile>...: each must authorize the app group. After an App ID gains a capability
# in the portal, the export can still reuse a team profile from before, cached in
# ~/Library/Developer/Xcode/UserData/Provisioning Profiles (the empty home folder doesn't hide it). It then
# signs an extension without the group, or with the wildcard profile, and the extension can't open the vaults.
check_profiles() {
  for p; do
    security cms -D -i "$p" >"$out/profile.plist"
    grep -q '<string>group.com.borodutch.plaintext</string>' "$out/profile.plist" && continue
    echo "${p#"$out"/}: its profile, $(plutil -extract Name raw "$out/profile.plist"), lacks group.com.borodutch.plaintext." \
      "Delete the cached copy (rm ~/\"Library/Developer/Xcode/UserData/Provisioning Profiles/$(plutil -extract UUID raw "$out/profile.plist")\".*) and run again." \
      "If it comes back, give that App ID the group under App Groups in the developer portal." >&2
    exit 1
  done
}

# granted <bundle>: what it was signed with, checked against the profile it carries (apple/direct/check.sh).
granted() {
  codesign -d --entitlements - --xml "$1" 2>/dev/null | plutil -convert xml1 -o "$out/signed.plist" -
  sh apple/direct/check.sh "$out/signed.plist" "$1/Contents/embedded.provisionprofile"
}

# retry <command>...: for hdiutil ("Resource busy") and stapler (a ticket not out yet, just after Accepted).
retry() {
  n=0
  until "$@"; do
    [ $((n += 1)) -lt 4 ] || return 1
    sleep 20
  done
}

# notarize <file>: Apple's notary service, with the API key. It sometimes drops the connection while we wait: then keep
# waiting on the same submission, 70 minutes in all, within the release workflow's mac-app timeout.
notarize() {
  tries=0
  xcrun notarytool submit "$1" --key "$key" --key-id "$key_id" --issuer "$issuer" --wait --timeout 30m >"$out/notary.log" 2>&1 || true
  sub=$(awk '$1 == "id:" {print $2; exit}' "$out/notary.log")
  until grep -q 'status: Accepted' "$out/notary.log" || [ -z "$sub" ] || [ $((tries += 1)) -gt 2 ]; do
    xcrun notarytool wait "$sub" --key "$key" --key-id "$key_id" --issuer "$issuer" --timeout 20m >"$out/notary.log" 2>&1 || true
  done
  grep -q 'status: Accepted' "$out/notary.log" || {
    cat "$out/notary.log" >&2
    [ -z "$sub" ] || xcrun notarytool log "$sub" --key "$key" --key-id "$key_id" --issuer "$issuer" >&2 || true
    echo "Notarization failed" >&2
    exit 1
  }
}

if [ -n "$direct" ]; then
  archive macOS mac Plaintext.entitlements com.apple.application-identifier "-o runtime"
  app=$out/mac.xcarchive/Products/Applications/Plaintext.app
  for b in "$app" "$app"/Contents/PlugIns/*.appex; do granted "$b"; done
  codesign --verify --deep --strict "$app"
  mkdir "$out/dmg"
  ditto "$app" "$out/dmg/Plaintext.app"
  ln -s /Applications "$out/dmg/Applications"
  dmg=$out/plaintext-macos.dmg
  retry hdiutil create -quiet -ov -volname Plaintext -srcfolder "$out/dmg" -fs HFS+ -format UDZO "$dmg"
  codesign -s "$ident" $signopts "$dmg"
  security delete-keychain "$kc" # notarizing and stapling need only the API key
  notarize "$dmg"
  retry xcrun stapler staple -q "$dmg"
  # What Gatekeeper decides on a downloaded copy: the disk image by its stapled ticket, the app by the notary's record.
  spctl -a -t open --context context:primary-signature "$dmg"
  spctl -a -t exec "$out/dmg/Plaintext.app"
  echo "Plaintext $version ($build), Developer ID, notarized: $dmg"
  exit 0
fi

archive iOS ios Plaintext-iOS.entitlements application-identifier
archive macOS mac Plaintext.entitlements com.apple.application-identifier "-o runtime" # the project's hardened runtime
export_archive ios debugging
export_archive mac debugging
unzip -q "$out/ios/Plaintext.ipa" -d "$out/ios/unzipped"
check_profiles "$out"/ios/unzipped/Payload/Plaintext.app/embedded.mobileprovision "$out"/ios/unzipped/Payload/Plaintext.app/PlugIns/*.appex/embedded.mobileprovision \
  "$out"/mac/Plaintext.app/Contents/embedded.provisionprofile "$out"/mac/Plaintext.app/Contents/PlugIns/*.appex/Contents/embedded.provisionprofile
# The app's own profiles must carry its associated domain (Apple's security-key API refuses the RP ID without it)
# and, on iOS, NFC tag reading (SecurityKey.swift, NfcKey.swift). Missing: give the App ID that capability in the portal.
for p in "$out"/ios/unzipped/Payload/Plaintext.app/embedded.mobileprovision "$out"/mac/Plaintext.app/Contents/embedded.provisionprofile; do
  security cms -D -i "$p" | grep -q com.apple.developer.associated-domains ||
    { echo "${p#"$out"/}: its profile lacks Associated Domains" >&2; exit 1; }
done
security cms -D -i "$out"/ios/unzipped/Payload/Plaintext.app/embedded.mobileprovision | grep -q com.apple.developer.nfc.readersession.formats ||
  { echo "The iOS app's profile lacks NFC Tag Reading" >&2; exit 1; }
rm -rf "$out/ios/unzipped"
# The cloud signing must keep the host's own sandbox and group, or browsers start a host that can't reach the app.
codesign -d --entitlements - --xml "$out/mac/Plaintext.app/Contents/MacOS/plaintext-native-host" 2>/dev/null | grep -q '<string>ACWP4F58HZ.com.borodutch.plaintext</string>' ||
  { echo "The exported Mac app's plaintext-native-host lost its entitlements (apple/Host.entitlements)" >&2; exit 1; }
codesign -dv "$out/mac/Plaintext.app/Contents/MacOS/plaintext-native-host" 2>&1 | grep -q "^TeamIdentifier=$team$" ||
  { echo "The exported Mac app's plaintext-native-host isn't signed by team $team, so it can't reach the app's group" >&2; exit 1; }
# App Review refuses sandbox temporary exceptions (2.4.5(i), Mac 0.1.6): none in any of the Mac app's code.
for f in "$out/mac/Plaintext.app" "$out"/mac/Plaintext.app/Contents/PlugIns/*.appex "$out/mac/Plaintext.app/Contents/MacOS/plaintext-native-host"; do
  ! codesign -d --entitlements - --xml "$f" 2>/dev/null | grep -q 'temporary-exception' ||
    { echo "$f has a sandbox temporary exception, which App Review refuses" >&2; exit 1; }
done
ditto -c -k --keepParent "$out/mac/Plaintext.app" "$out/mac/Plaintext.zip" # for a Mac that gets it as a download
if [ -n "$upload" ]; then
  export_archive ios app-store-connect
  export_archive mac app-store-connect
fi
version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$out/mac/Plaintext.app/Contents/Info.plist")
echo "Plaintext $version ($build): $out/ios/Plaintext.ipa and $out/mac/Plaintext.app (zipped: $out/mac/Plaintext.zip)${upload:+, uploaded to App Store Connect}"

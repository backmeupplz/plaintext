#!/bin/sh
# Test builds of the iPhone/iPad and Mac app from the current checkout, signed in Apple's cloud with the
# App Store Connect API key, so the app group and the shared keychain group work (apple/TESTING.md says how
# to install them):
#   apple/release.sh           development builds: apple/build/release/ios/Plaintext.ipa for the team's registered
#                              iPhones and iPads, and apple/build/release/mac/Plaintext.app for its registered Macs.
#                              (The key may not sign Developer ID builds, which would run on any Mac.)
#   apple/release.sh --upload  also uploads both builds to App Store Connect for TestFlight, from main only.
#                              Only on Nikita's word. The upload may stall if the app record has no version for
#                              that platform yet (as Plain Wallet's did).
# The build number is the commit count of HEAD, which only grows on main; the version is Cargo.toml's.
# ASC_KEY_ID, ASC_ISSUER_ID and ASC_KEY_PATH (absolute) pick another API key. Needs rustup with the Apple targets.
set -eu
cd "$(dirname "$0")/.."
case "${1:-}" in
  --upload) upload=1 ;;
  "") upload= ;;
  *) echo "usage: apple/release.sh [--upload]" >&2; exit 2 ;;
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
# The version is the workspace's (Cargo.toml), whatever the Xcode project says.
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
[ -n "$version" ] || { echo "No version in Cargo.toml's [workspace.package]" >&2; exit 1; }
out=$PWD/apple/build/release
log=$out/xcodebuild.log
rm -rf "$out"
mkdir -p "$out"

# Release libraries for every slice, whatever PROFILE or TARGETS the caller has set for local or CI builds.
env -u TARGETS PROFILE=release sh apple/build-rust.sh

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
    CODE_SIGNING_ALLOWED=NO DEVELOPMENT_TEAM=$team CURRENT_PROJECT_VERSION="$build" MARKETING_VERSION="$version"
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
    codesign -f -s - ${5:-} --identifier com.borodutch.plaintext.native-host --entitlements apple/Host.entitlements "$host"
  fi
  sign "$app" "$2" "$3" "$4" "" "${5:-}"
}
# sign <bundle> <name> <entitlements> <application-identifier key> <bundle id suffix> [codesign options]
sign() {
  sed "s/\$(AppIdentifierPrefix)/$team./" "apple/$3" >"$out/$2.entitlements"
  /usr/libexec/PlistBuddy -c "Add :$4 string $team.com.borodutch.plaintext$5" \
    -c "Add :com.apple.developer.team-identifier string $team" "$out/$2.entitlements" >/dev/null
  codesign -f -s - ${6:-} --entitlements "$out/$2.entitlements" "$1"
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
ditto -c -k --keepParent "$out/mac/Plaintext.app" "$out/mac/Plaintext.zip" # for a Mac that gets it as a download
if [ -n "$upload" ]; then
  export_archive ios app-store-connect
  export_archive mac app-store-connect
fi
version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$out/mac/Plaintext.app/Contents/Info.plist")
echo "Plaintext $version ($build): $out/ios/Plaintext.ipa and $out/mac/Plaintext.app (zipped: $out/mac/Plaintext.zip)${upload:+, uploaded to App Store Connect}"

#!/bin/sh
# The Mac App Store screenshots: a local server where alice is on a trial with demo items and a
# shared Family vault, and the Debug app signed in to it (PT_SIGNIN, ShotDriver.swift) in a real
# 1440×900 window (2880×1800 on a Retina display; the store takes both), captured with screencapture
# as 01-items, 02-shared-vault and 03-watchtower JPEGs.
#   apple/mac-store-shots.sh <output dir>
# Needs apple/build-rust.sh first (TARGETS=aarch64-apple-darwin is enough). The window shows on screen
# for about half a minute, in the system's appearance. Uses port 7994 and a temporary folder.
#
# The Debug build runs unsandboxed and keeps alice in the legacy login keychain. It's launched without
# its extensions: macOS would register them, and another build's AutoFill extension reading her entries
# asks for the keychain password. Her entries and the Debug app's account list are removed afterwards.
set -eu
cd "$(dirname "$0")/.."
out=$(mkdir -p "$1" && cd "$1" && pwd)
tmp=$(mktemp -d)
app="$tmp/dd/Build/Products/Debug/Plaintext.app"
prefs=~/Library/Preferences/group.com.borodutch.plaintext.plist
# alice's legacy-keychain entries and the Debug app's account list, before the run (a killed run leaves them) and after.
forget() {
  for k in secret-key session session-ids; do
    security delete-generic-password -s com.borodutch.plaintext -a "alice@127.0.0.1:7994 $k" >/dev/null 2>&1 || true
  done
  defaults delete "$prefs" accounts 2>/dev/null || true
  rm -rf ~/Library/Application\ Support/Plaintext/vaults
}
cleanup() {
  pkill -f "$app/Contents/MacOS/Plaintext" || true
  [ -z "${server:-}" ] || kill "$server" 2>/dev/null || true
  forget
  rm -rf "$tmp"
}
trap cleanup EXIT
cargo build -q -p plaintext-server -p plaintext-cli
xcodebuild -quiet -project apple/Plaintext.xcodeproj -scheme Plaintext -configuration Debug -destination platform=macOS \
  -derivedDataPath "$tmp/dd" CODE_SIGN_IDENTITY=- CODE_SIGN_STYLE=Manual DEVELOPMENT_TEAM= CODE_SIGN_ENTITLEMENTS= build
rm -rf "$app/Contents/PlugIns"
codesign --force -s - "$app"
cat >"$tmp/wid.swift" <<'SWIFT'
import CoreGraphics
let pid = Int(CommandLine.arguments[1]) ?? 0
let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
if let w = list.first(where: { ($0[kCGWindowOwnerPID as String] as? Int) == pid && ($0[kCGWindowLayer as String] as? Int) == 0 }) { print(w[kCGWindowNumber as String]!) }
SWIFT
swiftc -O "$tmp/wid.swift" -o "$tmp/wid"

PLAINTEXT_TRIAL_DAYS=14 PLAINTEXT_TRIAL_QUOTA_MB=1024 PLAINTEXT_ADDR=127.0.0.1:7994 PLAINTEXT_DB="$tmp/db" target/debug/plaintext-server >"$tmp/server.log" 2>&1 &
server=$!
sleep 1
url=http://127.0.0.1:7994
pw="alice's long password"
cat >"$tmp/pt.exp" <<'EXP'
set timeout 60
spawn -noecho {*}$argv
expect {
  "Password for" { send "$env(PT_PW)\r"; exp_continue }
  "New password:" { send "$env(PT_PW)\r"; exp_continue }
  "Again:" { send "$env(PT_PW)\r"; exp_continue }
  "Password: " { send "correct-horse-42\r"; exp_continue }
  "otpauth" { send "JBSWY3DPEHPK3PXP\r"; exp_continue }
  eof
}
lassign [wait] pid spawnid os code
exit $code
EXP
pt() { PT_PW=$pw PLAINTEXT_HOME="$tmp/alice" PLAINTEXT_KEYCHAIN=file expect "$tmp/pt.exp" target/debug/plaintext "$@"; }
admin() { PT_PW=$pw PLAINTEXT_HOME="$tmp/admin" PLAINTEXT_KEYCHAIN=file expect "$tmp/pt.exp" target/debug/plaintext "$@"; }
# The first account is the admin and has no plan: alice joins on an invite, so she's on the trial.
admin signup --server $url --username admin >/dev/null
invite=$(admin user invite | grep -o -- '--invite [^ ]*' | cut -d' ' -f2 | tr -d '\r')
[ -n "$invite" ] || { echo "admin's invite didn't come out of plaintext user invite" >&2; exit 1; }
sk=$(pt signup --server $url --username alice --invite "$invite" | grep -o 'A1-[A-Z0-9-]*' | sed -n 1p)
pt add GitHub --username octo.alice --url https://github.com --generate --tag work --totp >/dev/null
pt add "Google" --username alice.martin@gmail.com --url https://accounts.google.com --generate >/dev/null
pt add "Northwind Bank" --username alice.martin --url https://northwind.example --generate --tag finance >/dev/null
pt add "Netflix" --username alice.martin@gmail.com --url https://netflix.com --generate >/dev/null
pt add "Figma" --username alice@studio.example --url https://figma.com --generate --tag work >/dev/null
pt add "Home Wi-Fi" --kind wifi --notes "The router is in the hall cupboard." >/dev/null
pt add "Old forum" --username alice --url http://forum.example --password >/dev/null
pt rm "Plaintext (127.0.0.1:7994)" >/dev/null # the login signup saved: a local address doesn't belong in the shots
pt vault create Family >/dev/null
pt add "Disney+" --username family.martin@gmail.com --url https://disneyplus.com --generate --vault Family >/dev/null
pt add "Electricity" --username martin.home --url https://power.example --generate --vault Family --tag bills >/dev/null

# The Debug app signs in only while it knows no account.
forget
open -n --stderr "$tmp/app.log" --env "PT_SIGNIN=$url	$sk	$pw" "$app"
n=0 seen=""
while [ $n -lt 120 ]; do
  sleep 0.5; n=$((n + 1))
  for name in $(grep -o 'PT_SIGNIN [a-z-]*' "$tmp/app.log" | cut -d' ' -f2); do
    case " $seen " in *" $name "*) continue ;; esac
    seen="$seen $name"
    case $name in
      done) exit 0 ;;
      failed) tail -3 "$tmp/app.log" >&2; exit 1 ;;
    esac
    i=$(echo $seen | wc -w | tr -d ' ')
    window=$("$tmp/wid" "$(pgrep -n -f "$app/Contents/MacOS/Plaintext" || echo 0)")
    [ -n "$window" ] || { echo "The app's window isn't on screen" >&2; exit 1; }
    screencapture -x -o -l"$window" "$tmp/$name.png"
    sips -s format jpeg -s formatOptions 95 "$tmp/$name.png" --out "$out/0$i-$name.jpg" >/dev/null
    echo "$out/0$i-$name.jpg"
  done
done
echo "The app didn't finish its screens in a minute" >&2
tail -5 "$tmp/app.log" >&2
exit 1

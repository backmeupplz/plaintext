#!/bin/bash
# Fill and save, end to end, in Chrome and Firefox, against a fresh local server, the full view
# (full.mjs, full-firefox.mjs), then the Safari build's scripts in Chrome against a stand-in for the app (safari.mjs).
#   npm ci --prefix extension/test/browsers
#   CHROME_PATH=... FIREFOX_PATH=... extension/test/browsers/run.sh [shots dir]
# Needs extension/dist (python3 extension/package.py).
# Uses ports 8080 (server), 8090 and 8091 (test sites).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
shots=${1:-$here/shots}
tmp=$(mktemp -d)
export TMPDIR="$tmp" MAC_CHROMIUM_TMPDIR="$tmp" # the browsers' profiles and Chrome's own temp files, so the trap deletes them too
trap 'trap "" HUP INT TERM; kill $(jobs -p) 2>/dev/null || true; rm -rf "$tmp"' EXIT
(cd "$root" && cargo build -q -p plaintext-server)
node "$here/site.mjs" 8090 8091 >"$tmp/site.log" 2>&1 &
server=
# A fresh server, with no accounts yet.
fresh() {
  if [ -n "$server" ]; then kill "$server"; wait "$server" 2>/dev/null || true; fi
  rm -f "$tmp"/pt.db*
  PLAINTEXT_ADDR=127.0.0.1:8080 PLAINTEXT_DB="$tmp/pt.db" "$root/target/debug/plaintext-server" >"$tmp/server.log" 2>&1 &
  server=$!
  sleep 1
}
# A fresh server and demo account; its Secret Key goes to $tmp/sk.
seed() {
  fresh
  (cd "$root" && PLAINTEXT_SEED=http://localhost:8080 cargo test -q -p plaintext-wasm --test extension seed -- --ignored --nocapture 2>/dev/null) >"$tmp/seed"
  sed -n 's/^secret key //p' "$tmp/seed" >"$tmp/sk"
  # A second account with its own password, for unlocking accounts one at a time.
  BOB_SK=$(sed -n 's/^bob secret key //p' "$tmp/seed")
  export BOB_SK
}
pw='correct horse battery staple'
SITE=http://localhost:8090
seed
node "$here/chrome.mjs" chrome "$root/extension/dist/chrome" http://localhost:8080 "$(cat "$tmp/sk")" "$pw" "$shots/chrome"
PLAINTEXT_SEED_SHARED=1 seed
node "$here/passkeys.mjs" "$root/extension/dist/chrome" http://localhost:8080 "$(cat "$tmp/sk")" "$pw" "$shots/passkeys"
seed
node "$here/http-auth.mjs" chrome "$root/extension/dist/chrome" http://localhost:8080 "$(cat "$tmp/sk")" "$pw" "$shots/http-auth"
node "$here/http-auth.mjs" firefox "$(ls "$root"/extension/dist/plaintext-firefox-*.xpi | head -1)" http://localhost:8080 "$(cat "$tmp/sk")" "$pw" "$shots/http-auth"
node "$here/firefox.mjs" "$(ls "$root"/extension/dist/plaintext-firefox-*.xpi | head -1)" http://localhost:8080 "$(cat "$tmp/sk")" "$pw" "$shots/firefox"
# The full view (app.html): signing up there, every screen, and the session it shares with the popup.
fresh
node "$here/full.mjs" "$root/extension/dist/chrome" http://localhost:8080 "$SITE" "$shots/full"
fresh
node "$here/full-firefox.mjs" "$(ls "$root"/extension/dist/plaintext-firefox-*.xpi | head -1)" http://localhost:8080 "$SITE" "$shots/full-firefox"
python3 "$root/extension/package.py" safari "$tmp/safari" >/dev/null
node "$here/safari.mjs" "$tmp/safari" "$shots/safari"

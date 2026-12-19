#!/bin/sh
# AutoFill and passkeys on a simulator: starts a local server with alice and a
# login for a local sign-in page, then runs AutoFillTests, which signs alice in,
# turns on AutoFill and fills the page in Safari. With PASSKEY=1 it registers
# a passkey on a local WebAuthn page instead and signs in with it. With CX=1 it
# exports a login from Apple's Passwords app to Plaintext (Credential Exchange, iOS 26+).
# With BIO=1 it checks that Face ID unlocks after sign-in and after a relaunch.
# With COPY=1 it checks that Copy in a revealed password takes all of it.
# With SHOTS=1 it takes screenshots of the password generator's button and sheet.
# With DELETE=1 it deletes alice from Settings → her account → Delete account.
# With PAIR=1 the CLI signs in as a new device by showing a code (`plaintext signin --qr`), which alice scans
# (pastes) under Settings → her account → Add a device; the CLI must then sign in with her password.
# With FEEDBACK=1 it sends feedback from first run, the item list and the iPad's sidebar: the simulator has no Mail,
# so each copies the address and details instead and says so.
# With FOLD=1 it folds and unfolds an iPhone Duo with an item open, in the editor and in Watchtower: really on a Duo
# simulator with HINGE=<duo-hinge> (github.com/tosbaha/duo-fold-control, tools/duo-hinge.m: clang -fobjc-arc
# -framework Foundation -o duo-hinge duo-hinge.m), else by turning any iPhone simulator sideways.
# STORE=1 with HINGE on a Duo simulator also keeps its inner display: inner-1 (Watchtower) and inner-2 (an item).
# With LANG_PICK=1 it picks Deutsch in Settings → Language and checks the app speaks German when it opens again.
# With SHOT_LANG=<code> (and STORE=1 for its demo items) it takes screenshots in that language: first run, the items,
# an item, Watchtower, Settings and the account.
# With STORE=1 it takes the App Store screenshots: alice joins an admin's server on a trial with the App
# Store's plans and some demo items. The Simulator's StoreKit shows the plans' real prices, so the plan shot is also
# the subscriptions' App Review screenshot.
# STORE=1 STORE_LANGS="de ar …" takes the listing's shots (the items, an item, Watchtower, and a Duo's inner display)
# in each of those languages instead, named <lang>-store-*, with the demo items renamed to each (tools/store/demo.json).
#   apple/autofill.sh <simulator name or id> <output dir>
# Needs apple/build-rust.sh first. Uses ports 7984 and 7985 and a temporary folder.
set -eu
cd "$(dirname "$0")/.."
sim=$1 out=$2
[ -z "${STORE_LANGS:-}" ] || [ "${STORE:-}" = 1 ] || { echo "STORE_LANGS takes the store screenshots: set STORE=1 too" >&2; exit 1; }
tmp=$(mktemp -d)
cargo build -q -p plaintext-server -p plaintext-cli
[ "${STORE:-}" = 1 ] && export PLAINTEXT_TRIAL_DAYS=14 PLAINTEXT_TRIAL_QUOTA_MB=1024 PLAINTEXT_APPLE_BUNDLE_ID=com.borodutch.plaintext \
  PLAINTEXT_APPLE_PRODUCTS=com.borodutch.plaintext.cloud.monthly,com.borodutch.plaintext.cloud.yearly
PLAINTEXT_ADDR=127.0.0.1:7984 PLAINTEXT_DB="$tmp/db" target/debug/plaintext-server >"$tmp/server.log" 2>&1 &
server=$!
# The page: a login form that says whether it got alice's password.
cat >"$tmp/index.html" <<'HTML'
<!doctype html><meta name="viewport" content="width=device-width"><title>Local site</title>
<form onsubmit="event.preventDefault(); out.textContent = 'Signed in as ' + u.value + ' with ' + (p.value === 'correct-horse-42' ? 'the right password' : 'a wrong password')">
<p><label>Email <input id=u name=username autocomplete=username></label></p>
<p><label>Password <input id=p name=password type=password autocomplete=current-password></label></p>
<p><button>Sign in</button></p></form><p id=out></p>
HTML
# And a WebAuthn page: registers a passkey for this host, then signs in with it and
# checks the signature itself (WebCrypto), against the key from registration.
cat >"$tmp/passkey.html" <<'HTML'
<!doctype html><meta name="viewport" content="width=device-width"><title>Passkey site</title>
<p><input id=u value="alice@example.com"></p><p><button id=reg>Register</button> <button id=auth>Sign in</button></p><p id=out></p>
<script>
const enc = (b) => btoa(String.fromCharCode(...new Uint8Array(b)))
const dec = (s) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0))
const say = (t) => (out.textContent = t)
// DER ECDSA signature to the raw r || s WebCrypto wants.
function raw(der) {
  const int = (i) => { const n = der[i + 1], v = der.slice(i + 2, i + 2 + n); return [new Uint8Array(32).map((_, k) => v[v.length - 32 + k] ?? 0), i + 2 + n] }
  const [r, next] = int(2), [s] = int(next)
  return new Uint8Array([...r, ...s])
}
reg.onclick = async () => {
  try {
    const c = await navigator.credentials.create({ publicKey: { challenge: crypto.getRandomValues(new Uint8Array(32)), rp: { name: 'Passkey site', id: location.hostname },
      user: { id: new TextEncoder().encode(u.value), name: u.value, displayName: u.value }, pubKeyCredParams: [{ type: 'public-key', alg: -7 }],
      authenticatorSelection: { residentKey: 'required', userVerification: 'required' } } })
    localStorage.pk = enc(c.response.getPublicKey())
    say('Registered a passkey')
  } catch (e) { say('Error: ' + e.message) }
}
auth.onclick = async () => {
  try {
    const challenge = crypto.getRandomValues(new Uint8Array(32))
    const a = await navigator.credentials.get({ publicKey: { challenge, rpId: location.hostname, userVerification: 'required' } })
    const cd = new Uint8Array(a.response.clientDataJSON)
    const sent = JSON.parse(new TextDecoder().decode(cd)).challenge
    const key = await crypto.subtle.importKey('spki', dec(localStorage.pk), { name: 'ECDSA', namedCurve: 'P-256' }, false, ['verify'])
    const data = new Uint8Array([...new Uint8Array(a.response.authenticatorData), ...new Uint8Array(await crypto.subtle.digest('SHA-256', cd))])
    const ok = await crypto.subtle.verify({ name: 'ECDSA', hash: 'SHA-256' }, key, raw(new Uint8Array(a.response.signature)), data)
    const same = sent === enc(challenge).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
    say(ok && same ? 'Signed in with a passkey: signature verified' : 'Signature did not verify')
  } catch (e) { say('Error: ' + e.message) }
}
</script>
HTML
(cd "$tmp" && exec python3 -m http.server 7985 --bind 127.0.0.1 >/dev/null 2>&1) &
site=$!
trap 'kill $server $site ${matcher:-} ${pairer:-} ${hinger:-} ${relabeler:-} 2>/dev/null; rm -rf "$tmp"' EXIT
sleep 1
url=http://127.0.0.1:7984
pw="alice's long password"
cat >"$tmp/pt.exp" <<'EXP'
set timeout 60
spawn -noecho {*}$argv
expect {
  "Password for" { send "$env(PT_PW)\r"; exp_continue }
  "New password:" { send "$env(PT_PW)\r"; exp_continue }
  "Again:" { send "$env(PT_PW)\r"; exp_continue }
  "Password: " { send "correct-horse-42\r"; exp_continue }
  eof
}
lassign [wait] pid spawnid os code
exit $code
EXP
pt() { PT_PW=$pw PLAINTEXT_HOME="$tmp/alice" PLAINTEXT_KEYCHAIN=file expect "$tmp/pt.exp" target/debug/plaintext "$@"; }
if [ "${STORE:-}" = 1 ]; then
  # The first account is the admin and has no plan: alice joins on an invite, so she's on the trial.
  admin() { PT_PW=$pw PLAINTEXT_HOME="$tmp/admin" PLAINTEXT_KEYCHAIN=file expect "$tmp/pt.exp" target/debug/plaintext "$@"; }
  admin signup --server $url --username admin >/dev/null
  invite=$(admin user invite | grep -o -- '--invite [^ ]*' | cut -d' ' -f2 | tr -d '\r')
  [ -n "$invite" ] || { echo "admin's invite didn't come out of plaintext user invite" >&2; exit 1; }
  sk=$(pt signup --server $url --username alice --invite "$invite" | grep -o 'A1-[A-Z0-9-]*' | sed -n 1p)
  pt add GitHub --username octo.alice --url https://github.com --generate --tag work >/dev/null
  pt add "Google" --username alice.martin@gmail.com --url https://accounts.google.com --generate >/dev/null
  pt add "Northwind Bank" --username alice.martin --url https://northwind.example --generate --tag finance >/dev/null
  pt add "Netflix" --username alice.martin@gmail.com --url https://netflix.com --generate >/dev/null
  pt add "Figma" --username alice@studio.example --url https://figma.com --generate --tag work >/dev/null
  pt add "Home Wi-Fi" --kind wifi --notes "The router is in the hall cupboard." >/dev/null
  pt add "Old forum" --username alice --url http://forum.example --password >/dev/null
  pt rm "Plaintext (127.0.0.1:7984)" >/dev/null # the login signup saved: a local address doesn't belong in the shots
else
  sk=$(pt signup --server $url --username alice | grep -o 'A1-[A-Z0-9-]*' | sed -n 1p)
  pt add "Local site" --username alice@example.com --password --url http://localhost:7985 >/dev/null
fi

# Enrolled Face ID (or Touch ID) that matches whenever something asks.
xcrun simctl spawn "$sim" notifyutil -s com.apple.BiometricKit.enrollmentChanged 1
xcrun simctl spawn "$sim" notifyutil -p com.apple.BiometricKit.enrollmentChanged
(while :; do
  xcrun simctl spawn "$sim" notifyutil -p com.apple.BiometricKit_Sim.pearl.match >/dev/null 2>&1
  xcrun simctl spawn "$sim" notifyutil -p com.apple.BiometricKit_Sim.fingerTouch.match >/dev/null 2>&1 # Touch ID (iPhone Duo)
  sleep 1
done) &
matcher=$!
xcrun simctl uninstall "$sim" com.borodutch.plaintext 2>/dev/null || true
tests=-only-testing:PlaintextUITests/AutoFillTests/testFillsALoginInSafari
[ "${PASSKEY:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testPasskeyInSafari
[ "${BIO:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testFaceIDAfterRelaunch
[ "${COPY:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testCopyTakesTheWholeRevealedPassword
[ "${SHOTS:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testGeneratorScreens
[ "${CX:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testCredentialExchangeFromPasswords
[ "${DELETE:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testDeleteAccount
[ "${STORE:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testStoreScreens
[ "${FOLD:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testFoldKeepsThePlace
[ "${FEEDBACK:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testFeedback
[ "${LANG_PICK:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testLanguagePicker
if [ -n "${STORE_LANGS:-}" ]; then
  # The test writes the next language to PT_RELABEL and waits for the demo items to have its names.
  export TEST_RUNNER_PT_LANGS="$STORE_LANGS" TEST_RUNNER_PT_RELABEL="$tmp/relabel"
  TEST_RUNNER_PT_LABELS=$(python3 -c 'import json, sys
demo = json.load(open("tools/store/demo.json"))
def t(lang, s): return json.load(open(f"i18n/{lang}.json")).get(s) or s
print(json.dumps({l: {"Items": t(l, "Items"), "Watchtower": t(l, "Watchtower"), "wifi": demo[l]["wifi"]} for l in sys.argv[1:]}))' $STORE_LANGS)
  export TEST_RUNNER_PT_LABELS
  (prev=en; while :; do
    if [ -f "$tmp/relabel" ]; then
      lang=$(cat "$tmp/relabel")
      eval "$(python3 tools/store/demo.py $prev "$lang")"
      prev=$lang && echo "$lang" >"$tmp/lang" && rm -f "$tmp/relabel"
    fi
    sleep 0.5
  done) &
  relabeler=$!
fi
[ -n "${SHOT_LANG:-}" ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testLanguageScreens && export TEST_RUNNER_PT_LANG=$SHOT_LANG
if [ "${PAIR:-}" = 1 ]; then
  tests=-only-testing:PlaintextUITests/AutoFillTests/testScanANewDevicesCode
  # The new device waits for the app, then types alice's password.
  sed 's/set timeout 60/set timeout 600/' "$tmp/pt.exp" >"$tmp/pair.exp"
  PT_PW=$pw PLAINTEXT_HOME="$tmp/newdevice" PLAINTEXT_KEYCHAIN=file expect "$tmp/pair.exp" target/debug/plaintext signin --qr --server $url >"$tmp/pair.log" 2>&1 &
  pairer=$!
  for _ in $(seq 30); do grep -q '^plaintext:pair:' "$tmp/pair.log" && break; sleep 1; done
  export TEST_RUNNER_PT_PAIR="$(grep -o '^plaintext:pair:[^[:space:]]*' "$tmp/pair.log")"
fi
if [ -n "${HINGE:-}" ]; then
  # The test writes the hinge's next state here; the test runner won't start on an unfolded Duo.
  "$HINGE" -d "$sim" closed >/dev/null
  export TEST_RUNNER_PT_HINGE="$tmp/hinge"
  mkdir -p "$out"
  rm -f "$out"/*inner-*.png # numbered from 1 on each run
  (while :; do
    if [ -f "$tmp/hinge" ]; then
      state=$(cat "$tmp/hinge")
      "$HINGE" -d "$sim" "$state" >/dev/null
      # XCUITest sees only the cover display: keep the inner one (LCD-1) as each unfold shows it.
      # Named after the language when there are several (STORE_LANGS): <lang>-inner-N.
      p=$(cat "$tmp/lang" 2>/dev/null || true) && p=${p:+$p-}
      [ "$state" = flat ] && sleep 3 && n=$(($(ls "$out" | grep "^${p}inner-" | wc -l) + 1)) && xcrun simctl io "$sim" screenshot --display=3 "$out/${p}inner-$n.png" >/dev/null 2>&1
      rm -f "$tmp/hinge"
    fi
    sleep 0.5
  done) &
  hinger=$!
fi
# A name means the newest runtime's simulator: pass an id for an older one.
dest=name; echo "$sim" | grep -Eq '^[0-9A-F-]{36}$' && dest=id
TEST_RUNNER_PT_SERVER=$url TEST_RUNNER_PT_SECRET_KEY=$sk TEST_RUNNER_PT_PASSWORD=$pw TEST_RUNNER_PT_SITE=http://localhost:7985/ \
  xcodebuild -quiet -project apple/Plaintext.xcodeproj -scheme UITests -destination "platform=iOS Simulator,$dest=$sim" \
  -derivedDataPath "${DERIVED_DATA:-apple/build}" -resultBundlePath "$tmp/result.xcresult" $tests test || status=$?
mkdir -p "$out"
xcrun xcresulttool export attachments --path "$tmp/result.xcresult" --output-path "$out" >/dev/null || true
[ -z "${status:-}" ] || { cp -R "$tmp/result.xcresult" "$out/"; tail -20 "$tmp/server.log"; exit "$status"; }
if [ "${PAIR:-}" = 1 ]; then
  for _ in $(seq 60); do grep -q 'Signed in as alice' "$tmp/pair.log" && break; sleep 1; done
  grep -q 'Signed in as alice' "$tmp/pair.log" || { echo "the CLI didn't sign in from the scanned code:" >&2; grep -v '▀\|▄\|█' "$tmp/pair.log" >&2; exit 1; }
  echo "The CLI signed in as alice from the code the app scanned."
fi

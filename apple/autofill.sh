#!/bin/sh
# AutoFill and passkeys on a simulator: starts a local server with alice and a
# login for a local sign-in page, then runs AutoFillTests, which signs alice in,
# turns on AutoFill and fills the page in Safari. With PASSKEY=1 it registers
# a passkey on a local WebAuthn page instead (looking at where it can go: her login, one in a shared vault, a new one) and
# signs in with it, both with PRF, whose outputs it then works out from the
# passkey's secret. With CX=1 it
# exports a login from Apple's Passwords app to Plaintext (Credential Exchange, iOS 26+).
# With FILEKEY=1 it makes a passkey in Apple's Passwords app on the real filekey.app, exports it to Plaintext and checks
# FileKey gets the same key from there (PRF, iOS 26.4+; needs the internet, and a freshly erased simulator: `simctl
# erase`, as the test leaves Passwords' AutoFill off).
# With BIO=1 it checks that Face ID unlocks after sign-in and after a relaunch.
# With COPY=1 it checks that Copy in a revealed password takes all of it.
# With INSERT=1 it inserts a card's number into a page's text field (AutoFill → Passwords in the field's menu, iOS 18).
# With SAVE=1 it signs up on a page with a new login and saves it to Plaintext when iOS offers to (iOS 26.2).
# With SHOTS=1 it takes screenshots of the password generator's button and sheet, a new username and the history.
# With DELETE=1 it deletes alice from Settings → her account → Delete account.
# With PAIR=1 the CLI signs in as a new device by showing a code (`plaintext signin --qr`), which alice scans
# (pastes) under Settings → her account → Add a device; the CLI must then sign in with her password.
# With FEEDBACK=1 it sends feedback from first run, the item list and the iPad's sidebar: the simulator has no Mail,
# so each copies the address and details instead and says so.
# With FOLD=1 it folds and unfolds an iPhone Duo with an item open, in the editor and in Watchtower: really on a Duo
# simulator with HINGE=<duo-hinge> (github.com/tosbaha/duo-fold-control, tools/duo-hinge.m: clang -fobjc-arc
# -framework Foundation -o duo-hinge duo-hinge.m), else by turning any iPhone simulator sideways.
# STORE=1 with HINGE on a Duo simulator also keeps its inner display: inner-1 (Watchtower) and inner-2 (an item).
# With HISTORY=1 it opens an earlier version from an item's History and restores it, deletes the item's passkey, merges
# two copies of a login and dismisses a two-factor finding in Watchtower and on the item, with Undo and Show again.
# With SELECT=1 it selects two items and deletes them with one Undo, merges two from two vaults, filters by a kind and
# a tag from the vault menu (the iPad's sidebar) and renames the tag (UI.md "Selecting many on a touch screen").
# With FOLDS=1 it narrows the list with the categories over it, folds an account's vaults and the tags away in the iPad's
# sidebar, picks a suggested tag in the editor, and goes between an item and its reused password's list in Watchtower.
# With SHARE=1 it shares an empty vault from the bar over its list with bob, offered by name, changes his role where he's
# listed and removes him.
# With ACCOUNTS=1 it goes through what's under each account in the vault menu or the sidebar, one of them locked.
# With PEOPLE=1 it makes a team, adds people by username, with a seat and vaults, and with a link, takes the unused link
# back, changes what one of them may open, disables and enables him, takes him out of the team and its vault, and
# deletes his account, all on the People page (UI.md "People").
# With SIDEBAR=1 it leaves Settings for each row of the iPad's sidebar, both ways up (on an iPhone Duo, with HINGE, unfolded).
# With NOTES=1 it reads a Wi-Fi item's QR code off the screen and checks its notes show their Markdown.
# With SSH=1 it generates an SSH key into a new item, then imports one with a passphrase; ssh-keygen checks both.
# With NEARBY=1 it checks Nearby at an item's place, elsewhere and refused, and puts the current location on an item.
# With REVEAL=1 it removes and moves revealed fields in the editor: the fields that take their places stay hidden.
# With SECTIONS=1 it removes sections in the editor, an empty one and one that holds something, which asks first.
# With TEMPLATES=1 it makes an item template from a card and one from scratch, an item from it, then deletes the template.
# With RELATED=1 it makes two items related and opens item links: over the list, over the editor, bad ones, and locked.
# With CODES=1 it opens one-time code links: into a login, over an editor, as a new login, bad ones, and locked.
# With RATE=1 it copies a username in an app first opened long ago, and iOS's rating dialog comes up, once.
# With LINK=1 it makes a share link that shows only the password, then deletes it from Your share links.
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
[ "${ACCOUNTS:-}" = 1 ] && export PLAINTEXT_TRIAL_DAYS=14
[ "${PEOPLE:-}" = 1 ] && export PLAINTEXT_TEAMS=1 PLAINTEXT_SIGNUP=open PLAINTEXT_SETUP_CODE=first-run-code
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
# A sign-up that really sends its form (iOS offers to save only then), and a field to insert a card's number into.
cat >"$tmp/signup.html" <<'HTML'
<!doctype html><meta name="viewport" content="width=device-width"><title>Sign up</title>
<form action=welcome.html><p><label>Email <input name=username autocomplete=username></label></p>
<p><label>Password <input name=password type=password autocomplete=new-password></label></p>
<p><button>Sign up</button></p></form>
HTML
echo '<!doctype html><meta name="viewport" content="width=device-width"><title>Welcome</title><p>Welcome</p>' >"$tmp/welcome.html"
cat >"$tmp/card.html" <<'HTML'
<!doctype html><meta name="viewport" content="width=device-width"><title>Pay</title>
<p><label>Card number <input id=c inputmode=numeric oninput="out.textContent = 'Got ' + c.value"></label></p><p id=out></p>
HTML
# And a WebAuthn page: registers a passkey for this host, then signs in with it and
# checks the signature itself (WebCrypto), against the key from registration, and that PRF gives what it gave then.
cat >"$tmp/passkey.html" <<'HTML'
<!doctype html><meta name="viewport" content="width=device-width"><title>Passkey site</title>
<p><input id=u value="alice@example.com"></p><p><button id=reg>Register</button> <button id=auth>Sign in</button></p><p id=out></p>
<script>
const enc = (b) => btoa(String.fromCharCode(...new Uint8Array(b)))
const dec = (s) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0))
const say = (t) => (out.textContent = t)
const prf = { eval: { first: new TextEncoder().encode('first'), second: new TextEncoder().encode('second') } }
const outputs = (c) => { const r = c.getClientExtensionResults().prf?.results; return r ? [r.first, r.second].map((b) => [...new Uint8Array(b)].map((x) => x.toString(16).padStart(2, '0')).join('')).join('-') : '' }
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
      authenticatorSelection: { residentKey: 'required', userVerification: 'required' }, extensions: { prf } } })
    if (!c.getClientExtensionResults().prf?.enabled) return say('No PRF: ' + JSON.stringify(c.getClientExtensionResults()))
    localStorage.prf = outputs(c)
    localStorage.pk = enc(c.response.getPublicKey())
    say('Registered a passkey')
  } catch (e) { say('Error: ' + e.message) }
}
auth.onclick = async () => {
  try {
    const challenge = crypto.getRandomValues(new Uint8Array(32))
    const a = await navigator.credentials.get({ publicKey: { challenge, rpId: location.hostname, userVerification: 'required', extensions: { prf } } })
    const cd = new Uint8Array(a.response.clientDataJSON)
    const sent = JSON.parse(new TextDecoder().decode(cd)).challenge
    const key = await crypto.subtle.importKey('spki', dec(localStorage.pk), { name: 'ECDSA', namedCurve: 'P-256' }, false, ['verify'])
    const data = new Uint8Array([...new Uint8Array(a.response.authenticatorData), ...new Uint8Array(await crypto.subtle.digest('SHA-256', cd))])
    const ok = await crypto.subtle.verify({ name: 'ECDSA', hash: 'SHA-256' }, key, raw(new Uint8Array(a.response.signature)), data)
    const same = sent === enc(challenge).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
    if (!outputs(a) || (localStorage.prf && localStorage.prf !== outputs(a))) return say('PRF: ' + outputs(a) + ' after ' + localStorage.prf)
    fetch('prf-' + outputs(a)) // for the script, in the server's log
    say(ok && same ? 'Signed in with a passkey: signature verified' : 'Signature did not verify')
  } catch (e) { say('Error: ' + e.message) }
}
</script>
HTML
(cd "$tmp" && exec python3 -m http.server 7985 --bind 127.0.0.1 >/dev/null 2>"$tmp/site.log") &
site=$!
trap 'kill $server $site ${matcher:-} ${pairer:-} ${hinger:-} ${relabeler:-} ${payer:-} 2>/dev/null; rm -rf "$tmp"' EXIT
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
pt() { env -u PLAINTEXT_AGENT_KEY -u PLAINTEXT_SERVER -u PLAINTEXT_ACCOUNT PT_PW="$pw" PLAINTEXT_HOME="$tmp/alice" PLAINTEXT_KEYCHAIN=file expect "$tmp/pt.exp" target/debug/plaintext "$@"; }
if [ "${STORE:-}" = 1 ]; then
  # The first account is the admin and has no plan: alice joins on an invite, so she's on the trial.
  admin() { env -u PLAINTEXT_AGENT_KEY -u PLAINTEXT_SERVER -u PLAINTEXT_ACCOUNT PT_PW="$pw" PLAINTEXT_HOME="$tmp/admin" PLAINTEXT_KEYCHAIN=file expect "$tmp/pt.exp" target/debug/plaintext "$@"; }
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
  sk=$(pt signup --server $url --username alice ${PLAINTEXT_SETUP_CODE:+--invite $PLAINTEXT_SETUP_CODE} | grep -o 'A1-[A-Z0-9-]*' | sed -n 1p)
  pt add "Local site" --username alice@example.com --password --url http://localhost:7985 >/dev/null
  pt add "Visa" --kind card --field "Number=4242 4242 4242 4242" --field "Verification number=123" --field "PIN=9999" >/dev/null
  if [ "${HISTORY:-}" = 1 ]; then
    # A login with a passkey (Bitwarden's export of one), then two saves for its History.
    python3 -c 'import json, sys; d = json.load(open(sys.argv[1])); d["items"] = d["items"][:1]; json.dump(d, open(sys.argv[2], "w"))' \
      client/tests/fixtures/bitwarden-passkeys.json "$tmp/passkey.json"
    pt import bitwarden "$tmp/passkey.json" >/dev/null
    pt edit webauthn.io --notes "first notes" >/dev/null
    pt edit webauthn.io --notes "second notes" >/dev/null
    pt add Wiki --username alice --url https://wiki.example --generate >/dev/null
    pt add "Wiki (old)" --username alice --url https://wiki.example --generate >/dev/null
  fi
  if [ "${PASSKEY:-}" = 1 ]; then
    # The same login in a vault an agent is in: listed, never picked for her.
    pt vault create Team >/dev/null
    pt agent create deploy-bot --vault Team >/dev/null
    pt add "Team site" --username alice@example.com --generate --url http://localhost:7985 --vault Team >/dev/null
    pt add "Old shop" --username alice.old --generate >/dev/null # without a website: only a search finds it
  fi
  if [ "${NOTES:-}" = 1 ]; then
    notes=$(printf '# In the hall\nReset it with a **pin**, _slowly_, then type `admin#1*`.\n- [manual](https://router.example/m)\n- lights:\n  green, then blue\n\nOld code: a*b*c_d_e\n<b>not html</b>')
    pt add "Guest network" --kind wifi --field "Network name=Café; \"5G\"" --field 'Wireless password=p;a:s,s\w"' --field Security=WPA2 --notes "$notes" >/dev/null
  fi
  [ "${NEARBY:-}" = 1 ] && pt add "Gym locker" --kind note --location "Alexanderplatz 1, Berlin (52.5219, 13.4132)" >/dev/null
  if [ "${SSH:-}" = 1 ]; then
    ssh-keygen -q -t ed25519 -N 'open sesame' -C laptop -f "$tmp/id"
    TEST_RUNNER_PT_SSH_KEY=$(cat "$tmp/id")
    export TEST_RUNNER_PT_SSH_KEY
  fi
  if [ "${RELATED:-}" = 1 ]; then
    link() { pt get "$1" --link | grep -o 'plaintext://[^[:space:]]*'; }
    export TEST_RUNNER_PT_SITE_LINK="$(link "Local site")" TEST_RUNNER_PT_VISA_LINK="$(link Visa)"
  fi
  if [ "${RATE:-}" = 1 ]; then
    for i in $(seq 8); do pt add "Site $i" --username alice --url "https://site$i.example" --generate >/dev/null; done
  fi
  if [ "${SHARE:-}" = 1 ] || [ "${PEOPLE:-}" = 1 ]; then
    invite=$(pt user invite | grep -o -- '--invite [^ ]*' | cut -d' ' -f2 | tr -d '\r')
    env PT_PW="$pw" PLAINTEXT_HOME="$tmp/bob" PLAINTEXT_KEYCHAIN=file expect "$tmp/pt.exp" target/debug/plaintext signup --server $url --username bob --invite "$invite" >/dev/null
    pt vault create Family >/dev/null
  fi
  [ "${SIDEBAR:-}" = 1 ] && pt vault create Family >/dev/null
  if [ "${ACCOUNTS:-}" = 1 ]; then # bob's password is his own; he joined on an invite, so he's on the trial
    export TEST_RUNNER_PT_OTHER_PASSWORD="another long password"
    invite=$(pt user invite | grep -o -- '--invite [^ ]*' | cut -d' ' -f2 | tr -d '\r')
    TEST_RUNNER_PT_OTHER_KEY=$(env PT_PW="$TEST_RUNNER_PT_OTHER_PASSWORD" PLAINTEXT_HOME="$tmp/bob" PLAINTEXT_KEYCHAIN=file expect "$tmp/pt.exp" target/debug/plaintext signup --server $url --username bob --invite "$invite" | grep -o 'A1-[A-Z0-9-]*' | sed -n 1p)
    export TEST_RUNNER_PT_OTHER_KEY
  fi
  # carol signs up by herself, so nobody has verified her.
  [ "${PEOPLE:-}" = 1 ] && env PT_PW="$pw" PLAINTEXT_HOME="$tmp/carol" PLAINTEXT_KEYCHAIN=file expect "$tmp/pt.exp" target/debug/plaintext signup --server $url --username carol >/dev/null
  if [ "${SELECT:-}" = 1 ]; then
    pt add GitHub --username octo --url https://github.com --generate --tag work >/dev/null
    pt add Figma --username alice --url https://figma.com --generate --tag work >/dev/null
    pt add "Home Wi-Fi" --kind wifi --notes "hall" >/dev/null
    pt vault create Old >/dev/null
    pt add "Old GitHub" --username octo-old --generate --vault Old >/dev/null
  fi
  if [ "${FOLDS:-}" = 1 ]; then # the same password as Local site's, two of them one login
    pt add GitHub --username octo --url https://github.com --password --tag work >/dev/null
    pt add "Home Wi-Fi" --kind wifi --notes "hall" >/dev/null
    pt vault create Old >/dev/null
    pt add "GitHub (old)" --username octo --url https://github.com --password --tag family --vault Old >/dev/null
  fi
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
[ "${INSERT:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testInsertsACardField
[ "${SAVE:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testSavesANewLogin
[ "${SHOTS:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testGeneratorScreens
[ "${CX:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testCredentialExchangeFromPasswords
[ "${FILEKEY:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testFileKeyWithAPasskeyFromPasswords
[ "${DELETE:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testDeleteAccount
[ "${STORE:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testStoreScreens
[ "${FOLD:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testFoldKeepsThePlace
[ "${SELECT:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testSelectMany
[ "${FOLDS:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testCategoriesTagsAndReused
[ "${SHARE:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testSharesAVault
[ "${PEOPLE:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testPeople
[ "${ACCOUNTS:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testAccounts
[ "${SIDEBAR:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testSidebarLeavesSettings
[ "${LINK:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testShareLinkFields
[ "${FEEDBACK:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testFeedback
[ "${RATE:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testRatingDialog
[ "${HISTORY:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testHistoryPasskeysAndDismiss
[ "${NOTES:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testNotesAndWifiCode
[ "${SSH:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testSSHKeys
[ "${REVEAL:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testRevealStaysWithItsField
[ "${SECTIONS:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testRemoveSection
[ "${TEMPLATES:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testOwnTemplates
[ "${NEARBY:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testNearby
[ "${RELATED:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testRelatedItemsAndItemLinks
[ "${CODES:-}" = 1 ] && tests=-only-testing:PlaintextUITests/AutoFillTests/testCodeLinks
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
if [ "${PEOPLE:-}" = 1 ]; then
  # Stripe's and bob's part: the test writes `paid`, `subscribed` or `joined` to PT_PAY and waits for that to be done.
  export TEST_RUNNER_PT_PAY="$tmp/pay"
  (while :; do
    if [ -f "$tmp/pay" ]; then
      set=
      case $(cat "$tmp/pay") in
        joined) env PT_PW="$pw" PLAINTEXT_HOME="$tmp/bob" PLAINTEXT_KEYCHAIN=file expect "$tmp/pt.exp" target/debug/plaintext team join >/dev/null || { sleep 1; continue; } ;;
        paid) set="until = CAST(strftime('%s', 'now') AS INTEGER) + 30 * 86400, seats = 2" ;;
        *) set="subscription = 'sub_test', buyer = owner" ;;
      esac
      [ -z "$set" ] || sqlite3 -cmd '.timeout 5000' "$tmp/db" "UPDATE teams SET $set"
      rm -f "$tmp/pay"
    fi
    sleep 0.5
  done) &
  payer=$!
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
if [ "${PASSKEY:-}" = 1 ]; then
  pt get "Local site" --json | python3 -c 'import base64, hashlib, hmac, json, re, sys
text = sys.stdin.read()
item = json.loads(text[text.index("{"):text.rindex("}") + 1])
secret = base64.urlsafe_b64decode(item["passkeys"][-1]["fido2_extensions"]["hmacCredentials"]["credWithUV"] + "=")
want = "-".join(hmac.new(secret, hashlib.sha256(b"WebAuthn PRF\0" + i).digest(), hashlib.sha256).hexdigest() for i in (b"first", b"second"))
got = re.findall("GET /prf-([0-9a-f-]+)", open(sys.argv[1]).read())
sys.exit(0 if got and got[-1] == want else f"PRF gave the site {got}, not {want}")' "$tmp/site.log"
  echo "PRF gave the site what the passkey's secret makes."
fi
if [ "${PAIR:-}" = 1 ]; then
  for _ in $(seq 60); do grep -q 'Signed in as alice' "$tmp/pair.log" && break; sleep 1; done
  grep -q 'Signed in as alice' "$tmp/pair.log" || { echo "the CLI didn't sign in from the scanned code:" >&2; grep -v '▀\|▄\|█' "$tmp/pair.log" >&2; exit 1; }
  echo "The CLI signed in as alice from the code the app scanned."
fi
if [ "${SSH:-}" = 1 ]; then
  for item in "Deploy key" "Laptop key"; do
    pt ssh-key "$item" --save "$tmp/saved" >/dev/null
    pt get "$item" >"$tmp/shown"
    grep -qF "$(ssh-keygen -y -f "$tmp/saved" | cut -d' ' -f1,2)" "$tmp/shown" && grep -qF "$(ssh-keygen -l -f "$tmp/saved" | cut -d' ' -f2)" "$tmp/shown" ||
      { echo "ssh-keygen disagrees about $item" >&2; exit 1; }
    rm -f "$tmp/saved"
  done
  ssh-keygen -y -P 'open sesame' -f "$tmp/id" | cut -d' ' -f2 | grep -qFf - "$tmp/shown" || { echo "the imported key isn't the one given" >&2; exit 1; }
  echo "ssh-keygen agrees about both keys."
fi
if [ "${SAVE:-}" = 1 ]; then
  # On the server, where the app and every other device pick it up: the CLI sees it as alice's other device.
  pt get localhost --reveal | grep -q 'fresh-pass-77-x' || { echo "the saved login isn't on the server" >&2; pt ls >&2; exit 1; }
  echo "The new login reached the server."
fi

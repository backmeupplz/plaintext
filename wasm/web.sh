#!/bin/sh
# The rest of docs/app (wasm/build.sh web runs this after the wasm; rerun it
# yourself after editing anything there): copies the extension's lib/ files the
# web app shares, pins every script and stylesheet and the wasm in index.html
# (the import map's integrity, SRI, and the CSP's hash of the import map), and
# lists every file's SHA-256 in SHA256SUMS. CI fails if the result differs from
# what's committed. See DESIGN.md, "The web app".
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
app="$root/docs/app"
mkdir -p "$app/lib"
for f in icons.js net.js style.css ui.js; do cp "$root/extension/lib/$f" "$app/lib/$f"; done

sri() { # file -> sha256-<base64>, as SRI and CSP write a hash
  h=$(sha256sum "$1" | cut -c1-64) o=
  while [ -n "$h" ]; do
    o="$o$(printf '\\%03o' "0x${h%"${h#??}"}")"
    h=${h#??}
  done
  printf 'sha256-%s' "$(printf "$o" | base64)"
}

cd "$app"
map='{"integrity":{'
for f in app.js core.js lib/icons.js lib/net.js lib/ui.js pkg/plaintext_wasm.js; do map="$map\"./$f\":\"$(sri "$f")\","; done
map="${map%,}}}"
printf '%s' "$map" >map.tmp
sed -e "s|<script type=\"importmap\">.*</script>|<script type=\"importmap\">$map</script>|" \
  -e "s|'sha256-[^']*'|'$(sri map.tmp)'|" \
  -e "s|href=\"lib/style.css\" integrity=\"[^\"]*\"|href=\"lib/style.css\" integrity=\"$(sri lib/style.css)\"|" \
  -e "s|href=\"style.css\" integrity=\"[^\"]*\"|href=\"style.css\" integrity=\"$(sri style.css)\"|" \
  -e "s|src=\"app.js\" integrity=\"[^\"]*\"|src=\"app.js\" integrity=\"$(sri app.js)\"|" \
  -e "s|<meta name=\"plaintext-wasm\" content=\"[^\"]*\">|<meta name=\"plaintext-wasm\" content=\"$(sri pkg/plaintext_wasm_bg.wasm)\">|" \
  index.html >index.tmp
mv index.tmp index.html && rm map.tmp
find . -type f ! -name SHA256SUMS | sed 's|^\./||' | LC_ALL=C sort | while read -r f; do sha256sum "$f"; done >SHA256SUMS

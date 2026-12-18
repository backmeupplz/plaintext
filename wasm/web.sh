#!/bin/sh
# Writes docs/app, the web app as published, afresh from web/, the extension's
# lib/ files it shares and the wasm in web/pkg (wasm/build.sh web runs this after
# the wasm; rerun it yourself after editing web/ or extension/lib). Every script,
# stylesheet and the wasm is published under a name carrying its content's hash
# (app.js as app.<hash>.js), so a page never pairs with files from another
# deploy that a cache still holds. index.html pins them (the import map maps each
# module to its file and gives its integrity, SRI, the CSP's hash of the import
# map), SHA256SUMS lists every file's SHA-256, and server/src/web_bundle.rs lists
# them for the server. CI fails if the result differs from what's committed. See
# DESIGN.md, "The web app".
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
app="$root/docs/app"
rm -rf "$app"
mkdir -p "$app/lib" "$app/pkg"

sri() { # file -> sha256-<base64>, as SRI and CSP write a hash
  h=$(sha256sum "$1" | cut -c1-64) o=
  while [ -n "$h" ]; do
    o="$o$(printf '\\%03o' "0x${h%"${h#??}"}")"
    h=${h#??}
  done
  printf 'sha256-%s' "$(printf "$o" | base64)"
}
put() { # path as the source names it -> copied into docs/app under its hashed name, which it prints
  case $1 in lib/*) s="$root/extension/$1" ;; *) s="$root/web/$1" ;; esac
  p="${1%.*}.$(sha256sum "$s" | cut -c1-16).${1##*.}"
  cp "$s" "$app/$p"
  printf '%s' "$p"
}

cd "$app"
cp "$root/web/favicon.svg" .
imports= integrity= preload=
for f in app.js core.js lib/i18n.js lib/icons.js lib/net.js lib/ui.js pkg/plaintext_wasm.js; do
  p=$(put "$f")
  imports="$imports\"./$f\":\"./$p\","
  integrity="$integrity\"./$p\":\"$(sri "$p")\","
  # Every module but the entry starts loading with the page, not one import level at a time.
  if [ "$f" = app.js ]; then entry=$p; else preload="$preload<link rel=\"modulepreload\" href=\"$p\" integrity=\"$(sri "$p")\">"; fi
done
# Each language's strings, which lib/i18n.js imports only when the page speaks it: mapped and pinned, not preloaded,
# but English's plural forms, which it always imports.
for p in "$root"/extension/lib/i18n/*.js; do
  f=lib/i18n/$(basename "$p")
  mkdir -p lib/i18n && p=$(put "$f")
  imports="$imports\"./$f\":\"./$p\","
  integrity="$integrity\"./$p\":\"$(sri "$p")\","
  [ "$f" != lib/i18n/en.js ] || preload="$preload<link rel=\"modulepreload\" href=\"$p\" integrity=\"$(sri "$p")\">"
done
map="{\"imports\":{${imports%,}},\"integrity\":{${integrity%,}}}"
printf '%s' "$map" >map.tmp
maphash=$(sri map.tmp)
rm map.tmp
libcss=$(put lib/style.css)
css=$(put style.css)
wasm=$(put pkg/plaintext_wasm_bg.wasm)
# The WebAssembly too: core.js's fetch (same mode and credentials) takes this response, and still checks its hash.
sed -e "s|<script type=\"importmap\"></script>|<script type=\"importmap\">$map</script>$preload<link rel=\"preload\" href=\"$wasm\" as=\"fetch\" crossorigin>|" \
  -e "s|'sha256-IMPORTMAP'|'$maphash'|" \
  -e "s|href=\"lib/style.css\"|href=\"$libcss\" integrity=\"$(sri "$libcss")\"|" \
  -e "s|href=\"style.css\"|href=\"$css\" integrity=\"$(sri "$css")\"|" \
  -e "s|src=\"app.js\"|src=\"$entry\" integrity=\"$(sri "$entry")\"|" \
  -e "s|<meta name=\"plaintext-wasm\">|<meta name=\"plaintext-wasm\" content=\"$(sri "$wasm")\" data-src=\"$wasm\">|" \
  "$root/web/index.html" >index.html
# sed passes over a placeholder it doesn't find, which would publish a file unpinned under its plain name.
[ "$(grep -o 'integrity="sha256-' index.html | wc -l | tr -d ' ')" = 10 ] && grep -q '"imports"' index.html && grep -q 'data-src="pkg/' index.html &&
  grep -qF "'$maphash'" index.html || { echo "wasm/web.sh: web/index.html no longer has the placeholders this rewrites" >&2; exit 1; }
find . -type f ! -name SHA256SUMS | sed 's|^\./||' | LC_ALL=C sort | while read -r f; do sha256sum "$f"; done >SHA256SUMS
{
  echo '// Every file in docs/app, written by wasm/web.sh.'
  echo 'bundle!['
  find . -type f | sed 's|^\./||' | LC_ALL=C sort | while read -r f; do echo "    \"$f\","; done
  echo ']'
} >"$root/server/src/web_bundle.rs"

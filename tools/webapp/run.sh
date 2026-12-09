#!/bin/sh
# The web app end to end in Chrome, Firefox and WebKit, against a fresh local server that
# serves it itself (PLAINTEXT_WEB=1), as a self-hoster's would.
#   npm ci --prefix tools/webapp
#   tools/webapp/run.sh [shots dir]
# Needs Google Chrome, sqlite3, python3 (to give the CLI a terminal), and Playwright's Firefox and WebKit
# (cd tools/webapp && npx playwright-core install firefox webkit). Set BROWSERS=chrome to run only Chrome.
# Uses ports $PORT (default 18080, the server), $PORT+2 (a second copy of the app on another origin, as getplaintext.org
# is to a vault server) and $PORT+4 (docs/, as GitHub Pages serves it). Then a11y.mjs, with Chrome.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
shots=${1:-$here/shots}
port=${PORT:-18080} away=$((${PORT:-18080} + 2)) pages=$((${PORT:-18080} + 4))
tmp=$(mktemp -d)
trap 'kill $(jobs -p) 2>/dev/null || true; rm -rf "$tmp"' EXIT
(cd "$root" && cargo build -q --locked -p plaintext-server -p plaintext-cli)
up() { # wait for a server to answer
  for _ in $(seq 100); do curl -sf "http://127.0.0.1:$1/v1/info" >/dev/null && return; sleep 0.1; done
  echo "the server on port $1 didn't start"; cat "$tmp"/*.log; exit 1
}
# docs/ as GitHub Pages serves getplaintext.org: static files with no headers of their own (the share-link page at /s/).
python3 -m http.server -b 127.0.0.1 -d "$root/docs" "$pages" >"$tmp/pages.log" 2>&1 &
for _ in $(seq 100); do curl -sf "http://127.0.0.1:$pages/s/" >/dev/null && break; sleep 0.1; done
status=0
for browser in ${BROWSERS:-chrome firefox webkit}; do
  rm -f "$tmp"/pt.db* "$tmp"/static.db*
  PLAINTEXT_WEB=1 PLAINTEXT_TEAMS=1 PLAINTEXT_WEB_ORIGINS=http://127.0.0.1:$away PLAINTEXT_CHECKOUT_URL=https://buy.stripe.com/test_webapp PLAINTEXT_STRIPE_PORTAL_URL=https://billing.stripe.com/p/login/test_webapp PLAINTEXT_ADDR=127.0.0.1:$port PLAINTEXT_DB="$tmp/pt.db" "$root/target/debug/plaintext-server" >"$tmp/server.log" 2>&1 &
  server=$!
  PLAINTEXT_WEB=1 PLAINTEXT_ADDR=127.0.0.1:$away PLAINTEXT_DB="$tmp/static.db" "$root/target/debug/plaintext-server" >"$tmp/static.log" 2>&1 &
  static=$!
  up "$port"
  up "$away"
  SERVER_DB="$tmp/pt.db" node "$here/flows.mjs" "$browser" "http://127.0.0.1:$port" "$shots/$browser" "http://127.0.0.1:$away" "http://127.0.0.1:$pages" || status=1
  kill "$server" "$static"
  wait "$server" "$static" 2>/dev/null || true
done
# Accessibility (a11y.mjs), once, in Chrome, on a server of its own.
case " ${BROWSERS:-chrome} " in *" chrome "*)
  rm -f "$tmp"/pt.db*
  PLAINTEXT_WEB=1 PLAINTEXT_NOTICE='Our terms change on 1 January.' PLAINTEXT_NOTICE_URL=https://getplaintext.org/terms/ PLAINTEXT_ADDR=127.0.0.1:$port PLAINTEXT_DB="$tmp/pt.db" "$root/target/debug/plaintext-server" >"$tmp/server.log" 2>&1 &
  server=$!
  up "$port"
  node "$here/a11y.mjs" "http://127.0.0.1:$port" "$shots/a11y" || status=1
  kill "$server"
  wait "$server" 2>/dev/null || true
esac
exit $status

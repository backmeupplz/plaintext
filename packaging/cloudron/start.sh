#!/bin/bash
# Cloudron starts this as root: /app/data is the only writable, backed-up folder, and backups and restores may hand it
# back owned by root, so it's given to the cloudron user every start before the server runs as that user.
set -eu
chown -R cloudron:cloudron /app/data
# Logins are signed for the address clients use, which Cloudron knows; PLAINTEXT_URL in the app's environment adds others.
export PLAINTEXT_URL="$CLOUDRON_APP_ORIGIN${PLAINTEXT_URL:+,$PLAINTEXT_URL}"
export PLAINTEXT_DB=/app/data/plaintext.db PLAINTEXT_ADDR=0.0.0.0:8080
# Cloudron's own proxy is the only way in, and it sets X-Forwarded-For.
export PLAINTEXT_TRUST_PROXY=1
exec gosu cloudron:cloudron /app/code/plaintext-server

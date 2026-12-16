#!/bin/sh
# Pushes the Cloudron image, IMAGE:VERSION-cloudron (amd64, Cloudron's only platform): the release's static server
# binary and start.sh on cloudron/base, assembled without a Docker daemon like packaging/image.sh. Prints its digest.
#   packaging/cloudron/image.sh ghcr.io/backmeupplz/plaintext-server 0.1.0 dist     (needs crane, logged in)
set -eu
img=$1 version=$2 dist=$3
base=cloudron/base:6.0.2@sha256:3b2c72e405f6e04abd52d22fc285e08710df9e6bdaef3c1850b0c27f00d5bc7b
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
tar -xzf "$dist/plaintext-server-x86_64-unknown-linux-musl.tar.gz" -C "$tmp" plaintext-server
cp "$(dirname "$0")/start.sh" "$tmp/start.sh"
python3 - "$tmp" <<'PY'
import sys, tarfile
d = sys.argv[1]
with tarfile.open(f"{d}/layer.tar", "w", format=tarfile.PAX_FORMAT) as t:
    for name in ("app", "app/code"):
        i = tarfile.TarInfo(name); i.type, i.mode = tarfile.DIRTYPE, 0o755; t.addfile(i)
    for name in ("plaintext-server", "start.sh"):
        with open(f"{d}/{name}", "rb") as f:
            i = tarfile.TarInfo(f"app/code/{name}"); i.mode = 0o755; i.size = f.seek(0, 2); f.seek(0); t.addfile(i, f)
PY
appended=$(crane append -b "$base" -f "$tmp/layer.tar" -t "$img:$version-cloudron")
crane mutate "$appended" -t "$img:$version-cloudron" --cmd /app/code/start.sh --workdir /app/code \
  -l org.opencontainers.image.source=https://github.com/backmeupplz/plaintext \
  -l org.opencontainers.image.version="$version" -l org.opencontainers.image.licenses=MIT >/dev/null
crane digest "$img:$version-cloudron"

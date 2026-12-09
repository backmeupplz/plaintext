#!/usr/bin/env bash
# Uploads the .deb and .rpm files in DIR to the Debian and RPM package registries of OWNER on a Forgejo server, which
# keep the apt and dnf repositories and sign them with OWNER's key. A package already there with the same version
# (a re-run, which rebuilds them) is replaced. The token (FJ_TOKEN) needs the write:package scope.
#   FJ_TOKEN=… packaging/forgejo-packages.sh https://git.borodutch.com backmeupplz dist
# People will add them with (for docs/docs/cli and README.md once packages are on there):
#   apt: deb [signed-by=…] https://git.borodutch.com/api/packages/backmeupplz/debian stable main
#   dnf: /etc/yum.repos.d/plaintext.repo with baseurl=https://git.borodutch.com/api/packages/backmeupplz/rpm,
#        repo_gpgcheck=1, gpgcheck=0 and gpgkey=…/rpm/repository.key: the signed metadata carries each package's sum.
#        Not Forgejo's own rpm.repo, which asks dnf to check signatures on the packages, and Forgejo doesn't sign those.
set -euo pipefail
api=$1/api/packages/$2
dir=$3
auth=(-H "Authorization: token $FJ_TOKEN")

put() { # file, upload url, delete url: 409 means that version is there already
  local code
  code=$(curl -sS -o /dev/null -w '%{http_code}' "${auth[@]}" -T "$1" "$2")
  if [ "$code" = 409 ]; then
    curl -fsS -o /dev/null "${auth[@]}" -X DELETE "$3"
    code=$(curl -sS -o /dev/null -w '%{http_code}' "${auth[@]}" -T "$1" "$2")
  fi
  [ "$code" = 201 ] || { echo "uploading $(basename "$1") got HTTP $code" >&2; return 1; }
  echo "uploaded $(basename "$1")"
}

for f in "$dir"/*.deb; do
  name=$(dpkg-deb -f "$f" Package) version=$(dpkg-deb -f "$f" Version) arch=$(dpkg-deb -f "$f" Architecture)
  put "$f" "$api/debian/pool/stable/main/upload" "$api/debian/pool/stable/main/$name/$version/$arch"
done
for f in "$dir"/*.rpm; do
  read -r name version arch < <(rpm -qp --qf '%{NAME} %{VERSION}-%{RELEASE} %{ARCH}\n' "$f")
  put "$f" "$api/rpm/upload" "$api/rpm/package/$name/$version/$arch"
done

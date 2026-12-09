#!/usr/bin/env bash
# Pushes DIR/PKGBUILD (with pkgrel=1) and its .SRCINFO to the AUR package NAME, unless that would take the AUR back:
# - an older version never replaces a newer one, so an older release, or a re-run of one, changes nothing, except that
#   a release replaces the test builds of its own version (vercmp ranks 0.1.6_test.N above 0.1.6), whether they were
#   tagged before it or after, so a stable release always reaches the AUR (a re-run of it can replace a later test
#   build, which is fine: the signed release is what new installs should get);
# - the version the AUR has, with other sums (a re-run rebuilds the archives), gets the next pkgrel, so users update;
#   the same sums change nothing.
# Another run can push in between (a rejected push): then it looks again.
# For the release workflows: root in an archlinux container, with the user builder (who owns DIR) for makepkg and a
# key of the AUR account borodutch in $AUR_SSH_PRIVATE_KEY.
#   linux/packaging/aur-push.sh plaintext-bin pkg
set -euo pipefail
name=$1
dir=$2
version=$(sed -n 's/^pkgver=//p' "$dir/PKGBUILD")
mkdir -p ~/.ssh
printf '%s\n' "$AUR_SSH_PRIVATE_KEY" > ~/.ssh/aur
chmod 600 ~/.ssh/aur
echo 'aur.archlinux.org ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEuBKrPzbawxA/k2g6NcyV5jmqwJ2s+zpgZGZ7tpLIcN' > ~/.ssh/known_hosts
# ssh finds ~ through the user database, not $HOME, so it's named outright
export GIT_SSH_COMMAND="ssh -i $HOME/.ssh/aur -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=$HOME/.ssh/known_hosts"
aur=$(mktemp -d)/aur
for try in 1 2 3; do
  rm -rf "$aur"
  git clone "ssh://aur@aur.archlinux.org/$name.git" "$aur"
  old=$(sed -n 's/^pkgver=//p' "$aur/PKGBUILD" 2>/dev/null || true) # none in a new package
  if [ -n "$old" ] && [ "${old#"${version}_test."}" = "$old" ] && [ "$(vercmp "$version" "$old")" -lt 0 ]; then echo "the AUR has $old already"; exit 0; fi
  rel=1
  if [ "$old" = "$version" ]; then
    rel=$(sed -n 's/^pkgrel=//p' "$aur/PKGBUILD")
    cmp -s <(grep '^sha256sums' "$aur/PKGBUILD") <(grep '^sha256sums' "$dir/PKGBUILD") || rel=$((rel + 1))
  fi
  sed -i "s/^pkgrel=.*/pkgrel=$rel/" "$dir/PKGBUILD"
  su builder -c "cd '$dir' && makepkg --printsrcinfo > .SRCINFO"
  cp "$dir/PKGBUILD" "$dir/.SRCINFO" "$aur/"
  git -C "$aur" add PKGBUILD .SRCINFO
  git -C "$aur" diff --cached --quiet && exit 0
  git -C "$aur" -c user.name="github-actions[bot]" -c user.email="41898282+github-actions[bot]@users.noreply.github.com" \
    commit -m "$name $version"
  git -C "$aur" push origin HEAD:master && exit 0
done
exit 1

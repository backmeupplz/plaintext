#!/usr/bin/env bash
# The AppImage in DIST (linux/packaging/build.sh) starts on an Arch with no GTK: release.yml's appimage-check and a pull
# request's desktop job, and test-builds.yml. Run it as root on Arch, from the repository. SYNCED=1 when this run
# already synced pacman's package list (the job's first step did, for Node); otherwise this does. On Ubuntu 22.04, as a
# pull request's desktop job also runs it, it starts on the bundle's own C library.
# Usage: linux/packaging/check-appimage.sh dist
set -euo pipefail
# what every desktop has, and AppImages leave out, and a compositor to start it in
if command -v pacman; then
  pacman -S$([ -n "${SYNCED:-}" ] || echo yu) --noconfirm --needed fontconfig freetype2 harfbuzz fribidi e2fsprogs libglvnd mesa libx11 wayland sway
  if pacman -Q gtk4; then echo 'GTK is installed, so this proves nothing'; exit 1; fi
else
  apt-get update -qq
  DEBIAN_FRONTEND=noninteractive apt-get install -qq -y --no-install-recommends fontconfig libgl1 libegl1 libgles2 libgl1-mesa-dri libharfbuzz0b libfribidi0 sway dbus > /dev/null
  if dpkg -s libgtk-4-1 2> /dev/null; then echo 'GTK is installed, so this proves nothing'; exit 1; fi
  if [ "$(printf '%s\n' 2.39 "$(getconf GNU_LIBC_VERSION | cut -d' ' -f2)" | sort -V | head -n 1)" = 2.39 ]; then echo "this glibc is new enough, so this proves nothing"; exit 1; fi
fi
app=$(ls "$1"/plaintext-linux-*-x86_64.AppImage)
chmod +x "$app"
if command -v pacman; then
  linux/packaging/smoke.sh "$app" --appimage-extract-and-run
else # 22.04's sway won't start as root
  useradd -m smoke
  install -Dm755 -o smoke -t /tmp/smoke "$app" linux/packaging/smoke.sh
  su smoke -c "cd /tmp/smoke && ./smoke.sh './$(basename "$app")' --appimage-extract-and-run"
fi

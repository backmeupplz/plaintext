#!/usr/bin/env bash
# Starts the app (the command given) in a headless sway on a D-Bus session of its own, with a home of its own, and
# fails if it quits within 15 seconds or GLib, GTK or libadwaita warn, as they do about a missing style, widget
# template, pixbuf loader or GSettings schema. For CI; needs sway and dbus.
# Usage: linux/packaging/smoke.sh plaintext-desktop    or    linux/packaging/smoke.sh ./Plaintext.AppImage --appimage-extract-and-run
set -euo pipefail
dir=$(mktemp -d)
export XDG_RUNTIME_DIR=$dir/run HOME=$dir/home PLAINTEXT_DESKTOP_HOME=$dir/plaintext GTK_A11Y=none
# GTK draws with OpenGL through the system's Mesa, as on a desktop, in software since CI has no GPU. Every GTK from 4.14
# on takes "ngl" for it: the newest versions renamed it "gl" and print a notice, while Debian 13's takes "gl" for the old
# renderer it removed.
export GSK_RENDERER=ngl LIBGL_ALWAYS_SOFTWARE=1
mkdir -m 700 "$XDG_RUNTIME_DIR" "$HOME"
# A copy without the file capability Arch gives sway, which a container can't grant.
cp "$(command -v sway)" "$dir/sway"
SWAY=$dir/sway dbus-run-session -- bash -c '
  WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 "$SWAY" -c /dev/null > "$HOME/sway.log" 2>&1 &
  for i in $(seq 50); do sock=$(ls "$XDG_RUNTIME_DIR" | grep -m1 "^wayland-[0-9]*$" || true); [ -n "$sock" ] && break; sleep 0.2; done
  [ -n "$sock" ] || { cat "$HOME/sway.log"; exit 1; }
  WAYLAND_DISPLAY=$sock timeout 15 "$@" > "$HOME/app.log" 2>&1 && status=0 || status=$?
  kill %1
  cat "$HOME/app.log"
  [ "$status" = 124 ] || { echo "the app quit with $status before 15 seconds"; exit 1; }
  # Any warning fails it, except the portal missing interfaces (it has no display to start its GTK backend with
  # here, and a Flatpak asks it for more) and that notice, and so does GL failing, which GTK only mentions as it falls back to drawing without it.
  if grep -E "(WARNING|CRITICAL|ERROR) \*\*|Failed to realize renderer" "$HOME/app.log" | grep -v -e "No such interface .*org\.freedesktop\.portal\." -e "new GL renderer has been renamed to gl"; then exit 1; fi
  echo "ran 15 seconds without errors"
' smoke "$@"

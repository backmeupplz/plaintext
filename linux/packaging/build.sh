#!/usr/bin/env bash
# Builds the Linux app for release and packages it into <out dir>:
#   plaintext-linux-<version>-<arch>.tar.gz    a usr/ tree: plaintext-desktop with the browsers' native-messaging host
#                                               next to it (the app copies it from there, src/native.rs), the .desktop
#                                               file, the icons, the AppStream metainfo, the polkit action face unlock
#                                               asks for, and the license. It runs on the system's GTK 4 (4.14 or later)
#                                               and libadwaita (1.5 or later); aur/PKGBUILD installs it as it is.
#   plaintext-linux-<version>-<arch>.AppImage  the same with GTK 4, libadwaita, the Adwaita icons and the rest of their
#                                               libraries inside, for distributions without them. On a glibc older than
#                                               the build machine's it also runs on its own C library.
# Usage: linux/packaging/build.sh 0.1.4-test.153 dist
# Needs Rust and the packages .forgejo/workflows/test-builds.yml installs. The AppImage tools are downloaded and checked
# against the sums below.
set -euo pipefail
version=$1
mkdir -p "$2"
out=$(cd "$2" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
linux=$(dirname "$here")
arch=$(uname -m)
name=plaintext-linux-$version-$arch
work=$(mktemp -d)
part=$(mktemp -d "$out.XXXXXX") # on the same disk, so the files move from it at once
trap 'rm -rf "$work" "$part"' EXIT

cargo build --release --locked --manifest-path "$linux/Cargo.toml"
bin=${CARGO_TARGET_DIR:-$linux/target}/release

usr=$work/usr
id=com.borodutch.Plaintext
install -Dm755 -t "$usr/bin" "$bin/plaintext-desktop" "$bin/plaintext-native-host"
install -Dm644 -t "$usr/share/applications" "$here/$id.desktop"
install -Dm644 -t "$usr/share/icons/hicolor/scalable/apps" "$here/$id.svg"
install -Dm644 -t "$usr/share/icons/hicolor/256x256/apps" "$here/$id.png"
install -Dm644 -t "$usr/share/polkit-1/actions" "$linux/$id.policy"
install -Dm644 -t "$usr/share/licenses/plaintext-desktop" "$linux/../LICENSE"
# The built-in brand logos' licenses and credits (Font Awesome's CC BY asks for them).
install -Dm644 "$linux/../client/brands/LICENSE.md" "$usr/share/licenses/plaintext-desktop/BRANDS.md"
mkdir -p "$usr/share/metainfo"
sed -e "s/@VERSION@/$version/" -e "s/@DATE@/$(date -u +%F)/" "$here/$id.metainfo.xml" > "$usr/share/metainfo/$id.metainfo.xml"
chmod -R u=rwX,go=rX "$usr" # whatever the umask (CI's gave the metainfo 664)
desktop-file-validate "$usr/share/applications/$id.desktop"
appstreamcli validate --no-net "$usr/share/metainfo/$id.metainfo.xml"
tar --owner=0 --group=0 -czf "$part/$name.tar.gz" -C "$work" usr

# The AppImage: linuxdeploy copies in the libraries both binaries need, and its GTK plugin GTK's modules, pixbuf
# loaders and GSettings schemas, with an AppRun hook that points GTK at them.
case "$arch" in
  x86_64)
    linuxdeploy=c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d
    appimagetool=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
    runtime=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
    ;;
  aarch64)
    linuxdeploy=620095110d693282b8ebeb244a95b5e911cf8f65f76c88b4b47d16ae6346fcff
    appimagetool=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158
    runtime=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444
    ;;
  *) echo "no AppImage tools for $arch"; exit 1 ;;
esac
tools=$work/tools
mkdir "$tools"
fetch() {
  curl -sSfL --retry 3 -o "$tools/$1" "$2"
  echo "$3  $tools/$1" | sha256sum -c --quiet
  chmod +x "$tools/$1"
}
fetch linuxdeploy "https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-$arch.AppImage" $linuxdeploy
fetch linuxdeploy-plugin-gtk.sh https://raw.githubusercontent.com/linuxdeploy/linuxdeploy-plugin-gtk/7a3fbc31a9e5075073ff8790f26effbac5f84453/linuxdeploy-plugin-gtk.sh \
  b0f4cbc684a0103a9651f0955b635eaea0096b3a66c0f5a2c2aa337960375171
fetch appimagetool "https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-$arch.AppImage" $appimagetool
fetch runtime "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-$arch" $runtime

appdir=$work/Plaintext.AppDir
mkdir -p "$appdir/usr/share/icons"
cp -a "$usr/." "$appdir/usr/"
# GTK's own icons cover little of what the app shows; distributions without GTK may not have these.
cp -a /usr/share/icons/Adwaita "$appdir/usr/share/icons/"
# The tools are AppImages themselves, and containers have no FUSE to mount them.
export APPIMAGE_EXTRACT_AND_RUN=1
PATH="$tools:$PATH" DEPLOY_GTK_VERSION=4 linuxdeploy --appdir "$appdir" --plugin gtk \
  -e "$appdir/usr/bin/plaintext-desktop" -e "$appdir/usr/bin/plaintext-native-host" \
  -d "$appdir/usr/share/applications/$id.desktop" -i "$appdir/usr/share/icons/hicolor/256x256/apps/$id.png"
# The plugin's hook forces X11 and GTK_THEME, workarounds for GTK 3: GTK 4 runs natively on Wayland, and GTK_THEME
# would override libadwaita's own light and dark styles.
sed -i '/^export GTK_THEME=/d; /^export GDK_BACKEND=/d' "$appdir/apprun-hooks/linuxdeploy-plugin-gtk.sh"
# linuxdeploy's patchelf, setting each library's RUNPATH, breaks the resources built into GTK and libadwaita (their
# styles and widget templates go missing). So the libraries go back to the distribution's own files, and the two
# binaries get an RPATH instead: unlike a RUNPATH, it also finds what those libraries and their modules load.
multiarch=$(gcc -dumpmachine)
find "$appdir/usr/lib" -type f -name '*.so*' | while read -r f; do
  cp "/usr/lib/$multiarch/${f#"$appdir/usr/lib/"}" "$f"
done
# The system's GL driver (Mesa) loads into the app too, and the RPATH would hand it these older copies from the bundle,
# which can lack symbols it was built against: every system with Mesa has its own.
rm -f "$appdir/usr/lib/libelf.so.1" "$appdir/usr/lib/libzstd.so.1" "$appdir/usr/lib/libffi.so.8"
# libudev (security keys) reads the system's own udev database, so it comes from the system as well.
rm -f "$appdir/usr/lib/libudev.so.1"
# A glibc older than this machine's can't run any of it (Ubuntu 22.04, Debian 12), so there AppRun starts the app with
# the loader and the C library from here, and with the text libraries linuxdeploy leaves to the system, which are too old
# for this Pango. A newer system keeps its own, which get its security fixes and which its GL driver was built against.
# The loader sits next to the app because it's what /proc/self/exe names, and the app looks for the native-messaging host
# next to that.
loader=$(patchelf --print-interpreter "$appdir/usr/bin/plaintext-desktop")
install -Dm755 "$loader" "$appdir/usr/bin/$(basename "$loader")"
mkdir "$appdir/usr/lib/compat"
for f in libc.so.6 libm.so.6 libdl.so.2 libpthread.so.0 librt.so.1 libresolv.so.2 libutil.so.1 libanl.so.1 \
  libharfbuzz.so.0 libfreetype.so.6 libfontconfig.so.1 libfribidi.so.0; do
  cp -L "/usr/lib/$multiarch/$f" "$appdir/usr/lib/compat/"
done
glibc=$(getconf GNU_LIBC_VERSION | cut -d' ' -f2)
start='exec "$this_dir"/AppRun.wrapped "$@"'
grep -qxF "$start" "$appdir/AppRun" || { echo "linuxdeploy's AppRun changed"; exit 1; }
grep -vxF "$start" "$appdir/AppRun" > "$work/AppRun"
cat >> "$work/AppRun" <<EOF
# linux/packaging/build.sh: a glibc older than $glibc, or none, gets the bundle's
system=\$(getconf GNU_LIBC_VERSION 2> /dev/null | cut -d' ' -f2 || true)
if [ "\$(printf '%s\n' "$glibc" "\$system" | sort -V | head -n 1)" != "$glibc" ]; then
  exec "\$this_dir/usr/bin/$(basename "$loader")" --library-path "\$this_dir/usr/lib/compat" \\
    --argv0 "\$this_dir/AppRun.wrapped" "\$this_dir/usr/bin/plaintext-desktop" "\$@"
fi
$start
EOF
cat "$work/AppRun" > "$appdir/AppRun" # keeps its mode
# GTK, libadwaita and much of what they load are LGPL: each bundled library's package's copyright file goes along.
find "$appdir/usr/lib" -type f -name '*.so*' -printf '%P\n' | while read -r f; do
  dpkg -S "*/$multiarch/${f#compat/}" | sed 's/: \/.*//' | tr ',' '\n' | sed 's/^ *//; s/:.*//'
done | sort -u | while read -r p; do
  install -Dm644 "/usr/share/doc/$p/copyright" "$appdir/usr/share/doc/$p/copyright"
done
install -Dm644 /usr/share/doc/adwaita-icon-theme/copyright "$appdir/usr/share/doc/adwaita-icon-theme/copyright"
patchelf --force-rpath --set-rpath '$ORIGIN/../lib' "$appdir/usr/bin/plaintext-desktop" "$appdir/usr/bin/plaintext-native-host"
ARCH=$arch "$tools/appimagetool" --runtime-file "$tools/runtime" "$appdir" "$part/$name.AppImage"

# both at once, at the very end: a build cut short leaves neither (release.yml)
mv "$part"/* "$out/"
cd "$out"
sha256sum "$name.tar.gz" "$name.AppImage"

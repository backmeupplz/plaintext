{
  lib,
  rustPlatform,
  fetchFromGitHub,
  pkg-config,
  wrapGAppsHook4,
  desktop-file-utils,
  gtk4,
  libadwaita,
  adwaita-icon-theme,
  glib,
  cairo,
  pango,
  dbus,
  udev,
  nix-update-script,
}:

rustPlatform.buildRustPackage (finalAttrs: {
  pname = "plaintext-desktop";
  version = "0.1.8";

  src = fetchFromGitHub {
    owner = "backmeupplz";
    repo = "plaintext";
    tag = "v${finalAttrs.version}";
    hash = "sha256-jLXwwZtRiwYRfn4Hhm3Ws5Uy+gbh7EydG/7vqeTjtH4=";
  };

  # The GTK app is a Cargo workspace of its own in linux/, using crates from the root one.
  cargoRoot = "linux";
  buildAndTestSubdir = "linux";
  cargoHash = "sha256-sNpdCvV8ioMMU8lJEXEUt+7qULxM1oOEhKVqvkHG3r8=";

  nativeBuildInputs = [
    pkg-config
    wrapGAppsHook4
    desktop-file-utils
  ];

  buildInputs = [
    gtk4
    libadwaita
    glib
    cairo
    pango
    dbus
    udev
  ];

  # Looks for the Adwaita icons in /usr/share.
  checkFlags = [ "--skip=every_icon_exists" ];

  # The app copies plaintext-native-host, installed next to it, for the browsers to start,
  # so only the app itself gets the GTK wrapper.
  dontWrapGApps = true;

  postInstall = ''
    id=com.borodutch.Plaintext
    install -Dm644 -t $out/share/applications linux/packaging/$id.desktop
    install -Dm644 -t $out/share/icons/hicolor/scalable/apps linux/packaging/$id.svg
    install -Dm644 -t $out/share/icons/hicolor/256x256/apps linux/packaging/$id.png
    install -Dm644 -t $out/share/polkit-1/actions linux/$id.policy
    mkdir -p $out/share/metainfo
    # Its <releases> is filled in with the build's date for the release downloads; leave it out here.
    sed '/<releases>/,/<\/releases>/d' linux/packaging/$id.metainfo.xml > $out/share/metainfo/$id.metainfo.xml
    desktop-file-validate $out/share/applications/$id.desktop
  '';

  # The app's icons are always Adwaita's, whatever theme the desktop has.
  preFixup = ''
    gappsWrapperArgs+=(--prefix XDG_DATA_DIRS : "${adwaita-icon-theme}/share")
  '';

  postFixup = ''
    wrapGApp $out/bin/plaintext-desktop
  '';

  passthru.updateScript = nix-update-script { };

  meta = {
    description = "Password manager that encrypts your vaults on your devices before any server sees them";
    homepage = "https://getplaintext.org";
    changelog = "https://github.com/backmeupplz/plaintext/releases/tag/v${finalAttrs.version}";
    license = lib.licenses.mit;
    maintainers = with lib.maintainers; [ backmeupplz ];
    mainProgram = "plaintext-desktop";
    platforms = lib.platforms.linux;
  };
})

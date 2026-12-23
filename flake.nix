{
  description = "Plaintext: a post-quantum, end-to-end encrypted password manager";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" ];
      forEachSystem = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      commonMeta = lib: {
        homepage = "https://getplaintext.org";
        license = lib.licenses.mit;
      };
    in
    {
      packages = forEachSystem (pkgs:
        let
          lib = pkgs.lib;
          isLinux = pkgs.stdenv.hostPlatform.isLinux;
          plaintext = pkgs.rustPlatform.buildRustPackage {
            pname = "plaintext";
            version = (lib.importTOML ./Cargo.toml).workspace.package.version;
            src = self;
            cargoLock.lockFile = ./Cargo.lock;
            cargoBuildFlags = [ "-p" "plaintext-cli" ];
            # security keys go through hidapi, which needs libudev on Linux
            nativeBuildInputs = lib.optionals isLinux [ pkgs.pkg-config ];
            buildInputs = lib.optionals isLinux [ pkgs.udev ];
            doCheck = false; # ci.yml runs the tests
            meta = commonMeta lib // {
              description = "Post-quantum, end-to-end encrypted password manager: command line and MCP server";
              mainProgram = "plaintext";
            };
          };
        in
        {
          inherit plaintext;
          default = plaintext;
        }
        // lib.optionalAttrs isLinux {
          # The GTK 4 app (linux/, a workspace of its own that uses ffi/ and host/ from the root one).
          plaintext-desktop = pkgs.rustPlatform.buildRustPackage rec {
            pname = "plaintext-desktop";
            version = (lib.importTOML ./linux/Cargo.toml).package.version;
            src = self;
            # the commit's date, for the metainfo's release
            date = let d = self.lastModifiedDate or "19700101"; in
              "${builtins.substring 0 4 d}-${builtins.substring 4 2 d}-${builtins.substring 6 2 d}";
            cargoRoot = "linux";
            buildAndTestSubdir = "linux";
            cargoLock.lockFile = ./linux/Cargo.lock;
            nativeBuildInputs = with pkgs; [ pkg-config wrapGAppsHook4 desktop-file-utils ];
            buildInputs = with pkgs; [ gtk4 libadwaita glib cairo pango dbus ];
            doCheck = false;
            # Only the app gets the GTK wrapper: it copies plaintext-native-host, the file next to it, for the
            # browsers to start, so that has to stay the program itself.
            dontWrapGApps = true;
            postInstall = ''
              p=linux/packaging
              id=com.borodutch.Plaintext
              install -Dm644 -t $out/share/applications $p/$id.desktop
              install -Dm644 -t $out/share/icons/hicolor/scalable/apps $p/$id.svg
              install -Dm644 -t $out/share/icons/hicolor/256x256/apps $p/$id.png
              install -Dm644 -t $out/share/polkit-1/actions linux/$id.policy
              mkdir -p $out/share/metainfo
              sed -e "s/@VERSION@/${version}/" -e "s/@DATE@/${date}/" $p/$id.metainfo.xml > $out/share/metainfo/$id.metainfo.xml
              desktop-file-validate $out/share/applications/$id.desktop
            '';
            # The app's icons are always Adwaita's, whatever theme the desktop has (linux/src/ui.rs).
            preFixup = ''
              gappsWrapperArgs+=(--prefix XDG_DATA_DIRS : "${pkgs.adwaita-icon-theme}/share")
            '';
            postFixup = ''
              wrapGApp $out/bin/plaintext-desktop
            '';
            meta = commonMeta lib // {
              description = "Password manager that encrypts your vaults on your devices before any server sees them";
              mainProgram = "plaintext-desktop";
              platforms = lib.platforms.linux;
            };
          };
        });
    };
}

# Upstream distro packages

The packages submitted to distributions' own repositories, kept here as submitted. Once a distribution takes
one, its copy is the one that matters: nixpkgs' update bot bumps both nixpkgs packages there, and the Alpine and
Fedora maintainer does on each release.

The first bump past 0.1.8 needs two changes by hand in nixpkgs. The desktop app always shows the Adwaita icons, so
`plaintext-desktop` takes `adwaita-icon-theme` and puts it on the wrapper's `XDG_DATA_DIRS`, as
`nixpkgs/plaintext-desktop/package.nix` here does, which also skips the test that looks for them in `/usr/share`. It
also turns on the `brands` feature, whose logos carry their own licenses, so `plaintext-desktop` must install
`client/brands/LICENSE.md` as `$out/share/licenses/plaintext-desktop/BRANDS.md`, as `linux/packaging/build.sh` does,
and list the licenses that file names (`cc0`, `cc-by-40`, `cc-by-sa-40`, `cc-by-sa-30`) beside MIT.

| Distribution | Files | Built and checked with |
|---|---|---|
| nixpkgs | `nixpkgs/plaintext/package.nix` (command line), `nixpkgs/plaintext-desktop/package.nix` (Linux app), as `pkgs/by-name/pl/<name>/package.nix`, after a `maintainers: add backmeupplz` commit | `nix build` on aarch64-darwin and aarch64-linux |
| Alpine (aports `testing/`) | `alpine/` (command line, `plaintext-server` and its OpenRC service, with the system's libdbus and SQLite) | `abuild -r` and `apkbuild-lint` in `alpine:edge` |
| Fedora | `fedora/` (the command line from crates.io with vendored crates; spec from `rust2rpm -V auto plaintext-cli@<version>`) | `rpmbuild -ba` and `rpmlint` in `fedora:rawhide` |

Not submitted, and why:
- **Debian** wants every crate packaged on its own; 15 of the command line's crates aren't in Debian, and
  more only in other versions. The apt repository (`packaging/forgejo-packages.sh`) serves Debian and Ubuntu.
- **Gentoo GURU**: Gentoo forbids contributions made with AI tools (Council, 2024-04-14).
- **Homebrew core** takes a self-submission only from a GitHub repository with 90 forks, 90 watchers or 225 stars,
  normally at least 30 days old. The tap `backmeupplz/tap` covers Homebrew.
- **AppImageHub** tests on Ubuntu 22.04, and the AppImage, built on 24.04, needs glibc 2.39.

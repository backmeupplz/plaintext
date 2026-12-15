# The command line and the Linux app for Fedora Copr and the openSUSE Build Service, from a release's own signed
# archives, the same files as the release's .rpm packages: packaging/rpm/sources.sh fills in the version and fetches
# and checks the sources next to it. The app needs glibc 2.39, GTK 4.14 and libadwaita 1.5 or later, so it's only
# built where those are (Fedora, openSUSE Tumbleweed and Leap 16); the static command line goes everywhere.
Name:           plaintext
Version:        @VERSION@
Release:        1%{?dist}
Summary:        Post-quantum encrypted password manager: command line and MCP server
License:        MIT
URL:            https://getplaintext.org
Source0:        https://github.com/backmeupplz/plaintext/releases/download/v%{version}/plaintext-x86_64-unknown-linux-musl.tar.gz
Source1:        https://github.com/backmeupplz/plaintext/releases/download/v%{version}/plaintext-aarch64-unknown-linux-musl.tar.gz
Source2:        https://github.com/backmeupplz/plaintext/releases/download/v%{version}/plaintext-linux-%{version}-x86_64.tar.gz
ExclusiveArch:  x86_64 aarch64
Suggests:       gnome-keyring

# built and stripped already
%global debug_package %{nil}
%global __strip /bin/true

%if 0%{?fedora} || 0%{?suse_version} > 1500
%ifarch x86_64
%global with_desktop 1
%endif
%endif

%description
Plaintext keeps passwords, passkeys, one-time codes and files in vaults that are
encrypted on your devices before any server sees them.

%if 0%{?with_desktop}
%package        desktop
Summary:        Post-quantum encrypted password manager: desktop app
Suggests:       plaintext
Suggests:       fprintd
Suggests:       gnome-keyring

%description    desktop
The Plaintext desktop app for Linux (GTK 4 and libadwaita), with the browser
extension's native-messaging host and fingerprint and face unlock.
%endif

%prep
%setup -c -T
tar -xzf %{SOURCE2} usr/share/licenses/plaintext-desktop/LICENSE
cp usr/share/licenses/plaintext-desktop/LICENSE .
%ifarch x86_64
tar -xzf %{SOURCE0}
%endif
%ifarch aarch64
tar -xzf %{SOURCE1}
%endif
%if 0%{?with_desktop}
tar -xzf %{SOURCE2}
%endif

%build

%install
install -Dm755 plaintext %{buildroot}%{_bindir}/plaintext
%if 0%{?with_desktop}
cp -a usr/. %{buildroot}%{_prefix}/
%endif

%files
%license LICENSE
%{_bindir}/plaintext

%if 0%{?with_desktop}
%files desktop
%{_bindir}/plaintext-desktop
%{_bindir}/plaintext-native-host
%{_datadir}/applications/com.borodutch.Plaintext.desktop
%{_datadir}/icons/hicolor/scalable/apps/com.borodutch.Plaintext.svg
%{_datadir}/icons/hicolor/256x256/apps/com.borodutch.Plaintext.png
%{_datadir}/metainfo/com.borodutch.Plaintext.metainfo.xml
%{_datadir}/polkit-1/actions/com.borodutch.Plaintext.policy
%{_datadir}/licenses/plaintext-desktop
%endif

%changelog
* @DATE@ Nikita Kolmogorov <ubuntu@borodutch.com> - @VERSION@-1
- Plaintext @VERSION@: https://github.com/backmeupplz/plaintext/releases/tag/v@VERSION@

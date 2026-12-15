# Fedora Copr (borodutch/plaintext) builds the package "plaintext" from this repository's main branch with the make_srpm
# method, which runs this as root in a Fedora chroot with network: the source RPM of the latest release, from
# packaging/rpm. The release workflow's copr job starts it through the package's custom webhook.
top := $(dir $(abspath $(lastword $(MAKEFILE_LIST))))..

srpm:
	dnf -y install curl openssh-clients rpm-build
	$(top)/packaging/rpm/sources.sh latest "$(outdir)/sources"
	rpmbuild -bs --define "_sourcedir $(outdir)/sources" --define "_srcrpmdir $(outdir)" "$(outdir)/sources/plaintext.spec"

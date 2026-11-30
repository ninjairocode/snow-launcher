# COPR builds the source RPM with `make -f .copr/Makefile srpm outdir=...`
# ("make_srpm" method). It needs network for cargo vendor, which COPR's SRPM
# step has; the binary build itself is offline.
outdir ?= $(CURDIR)/target/rpm

srpm:
	dnf -y install cargo git python3 rpm-build
	packaging/rpm/make-srpm.sh $(outdir)

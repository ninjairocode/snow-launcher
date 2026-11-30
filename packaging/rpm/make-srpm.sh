#!/bin/bash
# Builds Snow Launcher's source RPM from this git checkout:
#   - the source tarball (git archive; tracked changes included, untracked
#     files not),
#   - the vendored crates (cargo vendor, from Cargo.lock),
#   - the spec, with the version, licenses and bundled crates filled in.
# Output, by default in target/rpm: the two tarballs, the spec and the .src.rpm.
# Run from the repository root:  packaging/rpm/make-srpm.sh [outdir]
# COPR runs it through .copr/Makefile.
set -euo pipefail

out="$(realpath -m "${1:-target/rpm}")"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)"
umu_version="$(sed -n 's/^- Version: \*\*\(.*\)\*\*$/\1/p' third_party/umu-launcher/README.md)"
packager="${PACKAGER:-ninjairocode}"
work="$out/work"
rm -rf "$work"
mkdir -p "$work" "$out"
[ -n "$version" ] && [ -n "$umu_version" ] || { echo "version not found" >&2; exit 1; }

echo "==> Source tarball for $version"
tree="$(git stash create)"
git archive --format=tar.gz --prefix="snow-launcher-$version/" \
    -o "$out/snow-launcher-$version.tar.gz" "${tree:-HEAD}"

echo "==> Vendored crates"
# Its advice on .cargo/config.toml goes to stderr; the spec writes that.
cargo vendor --locked --versioned-dirs "$work/vendor" > /dev/null 2> "$work/vendor.log" \
    || { cat "$work/vendor.log" >&2; exit 1; }
tar -C "$work" -cJf "$out/snow-launcher-$version-vendor.tar.xz" vendor

echo "==> Spec"
cargo tree --locked -e normal --target x86_64-unknown-linux-gnu \
    -p snowlauncher-gui -p snowlauncher-daemon -p snowlauncher-cli \
    --prefix none -f '{p}|{l}' > "$work/tree.txt"
license="$(python3 packaging/rpm/rpm_metadata.py license < "$work/tree.txt")"
python3 packaging/rpm/rpm_metadata.py bundled < "$work/tree.txt" > "$work/bundled.txt"
spec="$out/snow-launcher.spec"
python3 - "$spec" "$version" "$umu_version" "$license" "$work/bundled.txt" "$packager" << 'EOF'
import sys, time
spec, version, umu, license_, bundled, packager = sys.argv[1:]
text = open("packaging/rpm/snow-launcher.spec.in").read()
values = {
    "@VERSION@": version,
    "@UMU_VERSION@": umu,
    "@LICENSE@": license_,
    "@BUNDLED@": open(bundled).read().rstrip("\n"),
    "@DATE@": time.strftime("%a %b %d %Y", time.gmtime()),
    "@PACKAGER@": packager,
}
for key, value in values.items():
    text = text.replace(key, value)
assert "@" not in "".join(line for line in text.splitlines() if line.startswith(("Version", "License", "Provides"))), "unfilled value"
open(spec, "w").write(text)
EOF

echo "==> Source RPM"
rpmbuild -bs \
    --define "_sourcedir $out" \
    --define "_srcrpmdir $out" \
    "$spec"
rm -rf "$work"

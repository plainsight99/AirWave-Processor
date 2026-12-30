#!/bin/bash
# Builds the Linux program and packs it with its menu entry and icon:
#   dist/AirWave-Processor-<ver>-linux-<arch>.tar.gz
#
# Run on Linux, from the app folder:  ./packaging/linux/make-tarball.sh
# Needs Rust and the ALSA headers (Debian/Ubuntu: sudo apt install libasound2-dev pkg-config;
# Fedora: sudo dnf install alsa-lib-devel).
# To install from the unpacked folder:  ./install.sh  (into ~/.local, no root needed)
set -euo pipefail

cd "$(dirname "$0")/../.."
VERSION=$(grep -m1 '^version' Cargo.toml | sed 's/.*"\(.*\)".*/\1/')
NAME="AirWave-Processor-$VERSION-linux-$(uname -m)"
STAGE="target/linux-tarball/$NAME"

echo "== Building AirWave Processor $VERSION (release)"
cargo build --release

rm -rf target/linux-tarball
mkdir -p "$STAGE" dist
cp target/release/airwave-processor "$STAGE/"
cp packaging/linux/airwave-processor.desktop packaging/linux/install.sh "$STAGE/"
"$STAGE/airwave-processor" --write-icon "$STAGE/airwave-processor.png"
tar -czf "dist/$NAME.tar.gz" -C target/linux-tarball "$NAME"

echo
echo "Done:"
echo "  dist/$NAME.tar.gz"

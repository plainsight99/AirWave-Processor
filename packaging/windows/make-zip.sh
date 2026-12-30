#!/bin/bash
# Builds the Windows program (64-bit) and zips it:
#   dist/AirWave-Processor-<ver>-windows-x64.zip   airwave-processor.exe and a short README
#
# Run from the app folder, on Windows, macOS or Linux:  ./packaging/windows/make-zip.sh
# Needs the Rust target (rustup target add x86_64-pc-windows-gnu) and, when not on Windows,
# the MinGW-w64 linker (macOS: brew install mingw-w64; Debian/Ubuntu: apt install mingw-w64).
# The program needs nothing installed on the Windows side: it uses only DLLs Windows 10 and 11
# come with. It is not signed, so Windows SmartScreen asks before the first run.
set -euo pipefail

cd "$(dirname "$0")/../.."
TARGET="x86_64-pc-windows-gnu"
VERSION=$(grep -m1 '^version' Cargo.toml | sed 's/.*"\(.*\)".*/\1/')
ZIP="$PWD/dist/AirWave-Processor-$VERSION-windows-x64.zip"
STAGE="target/windows-zip/AirWave Processor"

echo "== Building AirWave Processor $VERSION for Windows (release)"
cargo build --release --target "$TARGET"

rm -rf "target/windows-zip" "$ZIP"
mkdir -p "$STAGE" dist
cp "target/$TARGET/release/airwave-processor.exe" "$STAGE/"
cp packaging/windows/README.txt "$STAGE/"
(cd target/windows-zip && zip -qr "$ZIP" "AirWave Processor")

echo
echo "Done:"
echo "  $ZIP"

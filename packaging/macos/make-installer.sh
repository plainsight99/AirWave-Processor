#!/bin/bash
# Builds the macOS installers for AirWave Processor:
#   dist/AirWave Processor.app        the app itself
#   dist/AirWave-Processor-<ver>.dmg  disk image: open it and drag the app to Applications
#   dist/AirWave-Processor-<ver>.pkg  installer package: double-click to install into Applications
#
# Run from the app folder:  ./packaging/macos/make-installer.sh
# Optional: SIGN_ID="Developer ID Application: Name (TEAMID)" to sign with your own certificate
# (otherwise the app is signed ad hoc and runs on this Mac; other Macs need right-click → Open).
set -euo pipefail

cd "$(dirname "$0")/../.."
APP_NAME="AirWave Processor"
BIN="airwave-processor"
VERSION=$(grep -m1 '^version' Cargo.toml | sed 's/.*"\(.*\)".*/\1/')
DIST="dist"
APP="$DIST/$APP_NAME.app"
WORK="target/macos-installer"

echo "== Building $APP_NAME $VERSION (release)"
cargo build --release
EXE="target/release/$BIN"

# A universal program (Apple silicon + Intel) when the Intel target is installed.
OTHER=""
case "$(uname -m)" in
  arm64) OTHER="x86_64-apple-darwin" ;;
  x86_64) OTHER="aarch64-apple-darwin" ;;
esac
if [ -n "$OTHER" ] && rustup target list --installed 2>/dev/null | grep -q "^$OTHER$"; then
  echo "== Also building for $OTHER (universal app)"
  cargo build --release --target "$OTHER"
  mkdir -p "$WORK"
  lipo -create "$EXE" "target/$OTHER/release/$BIN" -output "$WORK/$BIN"
  EXE="$WORK/$BIN"
fi

echo "== Making the app bundle"
rm -rf "$APP" "$WORK/icon.iconset"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$WORK/icon.iconset"
cp "$EXE" "$APP/Contents/MacOS/$BIN"

# Icon: the program draws it, sips scales it, iconutil packs it.
"$APP/Contents/MacOS/$BIN" --write-icon "$WORK/icon-1024.png"
for s in 16 32 128 256 512; do
  sips -z $s $s "$WORK/icon-1024.png" --out "$WORK/icon.iconset/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2))
  sips -z $d $d "$WORK/icon-1024.png" --out "$WORK/icon.iconset/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$WORK/icon.iconset" -o "$APP/Contents/Resources/AppIcon.icns"

PL="$APP/Contents/Info.plist"
cp packaging/macos/Info.plist "$PL"
pb() { /usr/libexec/PlistBuddy -c "$1" "$PL"; }
pb "Set :CFBundleVersion $VERSION"
pb "Set :CFBundleShortVersionString $VERSION"
pb "Add :CFBundleExecutable string $BIN"
pb "Add :CFBundlePackageType string APPL"
pb "Add :CFBundleIconFile string AppIcon"
pb "Add :CFBundleInfoDictionaryVersion string 6.0"
pb "Add :LSMinimumSystemVersion string 11.0"
pb "Add :LSApplicationCategoryType string public.app-category.music"
pb "Add :NSHighResolutionCapable bool true"
plutil -lint "$PL" >/dev/null

echo "== Signing"
xattr -cr "$APP"   # stray file attributes would otherwise end up in the package
if [ -n "${SIGN_ID:-}" ]; then
  codesign --force --options runtime --entitlements packaging/macos/entitlements.plist --sign "$SIGN_ID" "$APP"
else
  codesign --force --entitlements packaging/macos/entitlements.plist --sign - "$APP"
fi
codesign --verify --strict "$APP"

echo "== Making the disk image"
DMG="$DIST/AirWave-Processor-$VERSION.dmg"
STAGE="$WORK/dmg"
rm -rf "$STAGE" "$DMG"
mkdir -p "$STAGE"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
hdiutil create -volname "$APP_NAME" -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$DMG" >/dev/null

echo "== Making the installer package"
PKG="$DIST/AirWave-Processor-$VERSION.pkg"
rm -f "$PKG"
COPYFILE_DISABLE=1 pkgbuild --component "$APP" --install-location /Applications \
  --identifier org.airwave.processor --version "$VERSION" "$PKG" >/dev/null

echo
echo "Done:"
echo "  $APP"
echo "  $DMG"
echo "  $PKG"

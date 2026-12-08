#!/bin/bash
# Builds "RightClick Convert.app" (Apple Silicon + Intel) with its Finder
# extension, signs it and packs it into dist/mac/RightClick-Convert-mac.dmg.
#
#   mac/fetch_tools.sh && mac/build.sh
#
# Signing: ad hoc by default (fine for testing on your own Mac). Set
# MAC_SIGN_IDENTITY to a "Developer ID Application: ..." certificate in the
# keychain for a copy other people can open without warnings (then notarize).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
VERSION="$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)"
SIGN="${MAC_SIGN_IDENTITY:--}"
OUT="$ROOT/dist/mac"
APP="$OUT/RightClick Convert.app"
APPEX="$APP/Contents/PlugIns/RightClickConvertFinder.appex"
WORK="$OUT/work"
rm -rf "$OUT" && mkdir -p "$WORK"

echo "== Rust: app and converter, both architectures"
for T in aarch64-apple-darwin x86_64-apple-darwin; do
  MACOSX_DEPLOYMENT_TARGET=11.0 cargo build --release --target "$T" -p rightclick-convert -p rcc-engine
done
lipo -create target/{aarch64,x86_64}-apple-darwin/release/rightclick-convert -output "$WORK/rightclick-convert"

echo "== Finder menu catalog and icons"
"target/aarch64-apple-darwin/release/rcc-cli" --menu-catalog > "$WORK/menu.json"
"target/aarch64-apple-darwin/release/rcc-cli" --quiet --to png --out "$WORK" brand/logo.svg brand/compress.svg brand/tools.svg > /dev/null
ICONSET="$WORK/icon.iconset" && mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
  sips -z $s $s "$WORK/logo.png" --out "$ICONSET/icon_${s}x${s}.png" > /dev/null
  sips -z $((s * 2)) $((s * 2)) "$WORK/logo.png" --out "$ICONSET/icon_${s}x${s}@2x.png" > /dev/null
done
iconutil -c icns "$ICONSET" -o "$WORK/icon.icns"

echo "== Finder extension (Swift)"
for A in arm64 x86_64; do
  swiftc -O -parse-as-library -application-extension -module-name RightClickConvertFinder \
    -target "$A-apple-macos11.0" mac/finder/MenuPlan.swift mac/finder/FinderSync.swift \
    -framework Cocoa -framework FinderSync -Xlinker -e -Xlinker _NSExtensionMain \
    -o "$WORK/finder-$A"
done

echo "== Assemble the app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$APPEX/Contents/MacOS" "$APPEX/Contents/Resources"
sed "s/@VERSION@/$VERSION/g" mac/app/Info.plist > "$APP/Contents/Info.plist"
cp "$WORK/rightclick-convert" vendor/ffmpeg vendor/libpdfium.dylib vendor/libonnxruntime.dylib "$APP/Contents/MacOS/"
# The small model every face tool needs comes with the app; the large ones
# are downloaded the first time a tool is used.
mkdir -p "$APP/Contents/Resources/models"
cp models/bundled/*.onnx "$APP/Contents/Resources/models/"
cp LICENSE "$APP/Contents/Resources/LICENSE.txt"
cp licenses/THIRD-PARTY-NOTICES.txt vendor/onnxruntime-LICENSE.txt vendor/onnxruntime-ThirdPartyNotices.txt "$APP/Contents/Resources/"
cp "$WORK/icon.icns" "$APP/Contents/Resources/"
sed "s/@VERSION@/$VERSION/g" mac/finder/Info.plist > "$APPEX/Contents/Info.plist"
lipo -create "$WORK/finder-arm64" "$WORK/finder-x86_64" -output "$APPEX/Contents/MacOS/RightClickConvertFinder"
cp "$WORK/menu.json" "$APPEX/Contents/Resources/"
sips -z 16 16 "$WORK/logo.png" --out "$APPEX/Contents/Resources/convert.png" > /dev/null
sips -z 32 32 "$WORK/logo.png" --out "$APPEX/Contents/Resources/convert@2x.png" > /dev/null
sips -z 16 16 "$WORK/compress.png" --out "$APPEX/Contents/Resources/compress.png" > /dev/null
sips -z 32 32 "$WORK/compress.png" --out "$APPEX/Contents/Resources/compress@2x.png" > /dev/null
sips -z 16 16 "$WORK/tools.png" --out "$APPEX/Contents/Resources/tools.png" > /dev/null
sips -z 32 32 "$WORK/tools.png" --out "$APPEX/Contents/Resources/tools@2x.png" > /dev/null
plutil -lint "$APP/Contents/Info.plist" "$APPEX/Contents/Info.plist"

echo "== Sign ($SIGN)"
# Apple's notary service wants a secure timestamp; ad hoc signatures cannot have one.
TS="--timestamp"; [ "$SIGN" = "-" ] && TS="--timestamp=none"
# Inside out: helpers, the extension, then the app itself.
codesign --force $TS --options runtime --sign "$SIGN" "$APP/Contents/MacOS/ffmpeg" "$APP/Contents/MacOS/libpdfium.dylib" "$APP/Contents/MacOS/libonnxruntime.dylib"
codesign --force $TS --options runtime --sign "$SIGN" --entitlements mac/finder/finder.entitlements "$APPEX"
codesign --force $TS --options runtime --sign "$SIGN" --entitlements mac/app/app.entitlements "$APP"
codesign --verify --deep --strict --verbose=2 "$APP"

echo "== Disk image"
STAGE="$WORK/dmg" && mkdir -p "$STAGE"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
# hdiutil now and then fails with "Resource busy" while Spotlight or the
# security scanner still has the new files open; it works a moment later.
made=0
for try in 1 2 3 4 5; do
  if hdiutil create -volname "RightClick Convert" -srcfolder "$STAGE" -ov -format UDZO "$OUT/RightClick-Convert-mac.dmg"; then made=1; break; fi
  echo "hdiutil failed (try $try); waiting before trying again"
  sleep $((try * 5))
done
[ "$made" = 1 ] || { echo "the disk image could not be made"; exit 1; }
ls -lh "$OUT/RightClick-Convert-mac.dmg"
echo "built RightClick Convert $VERSION for Mac"

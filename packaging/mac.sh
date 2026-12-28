#!/usr/bin/env bash
# Makes dist/Jirst-mac-arm64.dmg for the first time and the zip for updates. On a Mac only.
# Usage: packaging/mac.sh 0.2.0 target/release/jirst
set -euo pipefail
version=$1 program=$2
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
app="$work/image/Jirst.app/Contents"
mkdir -p "$app/MacOS" "$app/Resources" "$work/jirst.iconset" dist
cp "$program" "$app/MacOS/jirst"
sed "s/VERSION/$version/" packaging/Info.plist >"$app/Info.plist"
plutil -lint "$app/Info.plist"
for size in 16 32 128 256 512; do
  sips -z $size $size packaging/mac-icon.png --out "$work/jirst.iconset/icon_${size}x$size.png" >/dev/null
  sips -z $((size * 2)) $((size * 2)) packaging/mac-icon.png --out "$work/jirst.iconset/icon_${size}x$size@2x.png" >/dev/null
done
iconutil -c icns "$work/jirst.iconset" -o "$app/Resources/jirst.icns"
# Without a paid certificate. A Mac with an Apple chip runs nothing without any signature.
codesign --force --sign - "$work/image/Jirst.app"
codesign --verify --strict "$work/image/Jirst.app"
ditto -c -k --keepParent "$work/image/Jirst.app" dist/Jirst-mac-arm64.zip
ln -s /Applications "$work/image/Applications"
hdiutil create -quiet -ov -volname Jirst -srcfolder "$work/image" -format UDZO dist/Jirst-mac-arm64.dmg

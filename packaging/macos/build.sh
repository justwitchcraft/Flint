#!/bin/sh
# Builds Flint.app for Macs with Apple and Intel processors, in a disk image in dist/.
set -eu
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
export MACOSX_DEPLOYMENT_TARGET=11.0
for target in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --release --locked --target "$target"
done

image=dist/image
app="$image/Flint.app/Contents"
rm -rf "$image"
mkdir -p "$app/MacOS" "$app/Resources/licenses"
lipo -create -output "$app/MacOS/flint" \
    target/aarch64-apple-darwin/release/flint target/x86_64-apple-darwin/release/flint
sed "s/VERSION/$version/" packaging/macos/Info.plist > "$app/Info.plist"
cp assets/fonts/*LICENSE* assets/fonts/*OFL* "$app/Resources/licenses"

icons=dist/flint.iconset
rm -rf "$icons"
mkdir "$icons"
for size in 16 32 128 256; do
    sips -z $size $size assets/flint.png --out "$icons/icon_${size}x$size.png" > /dev/null
done
for size in 16 128; do
    sips -z $((size * 2)) $((size * 2)) assets/flint.png --out "$icons/icon_${size}x$size@2x.png" > /dev/null
done
iconutil -c icns "$icons" -o "$app/Resources/flint.icns"
rm -r "$icons"

# Without a certificate of Apple this only says that nothing was changed since.
codesign --force --sign - "$image/Flint.app"
codesign --verify --strict "$image/Flint.app"
ln -s /Applications "$image/Applications"
hdiutil create -quiet -ov -fs HFS+ -format UDZO -volname Flint -srcfolder "$image" \
    "dist/Flint-$version-macos-universal.dmg"

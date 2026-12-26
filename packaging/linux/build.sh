#!/bin/sh
# Builds an archive for any distribution and a package for Debian and Ubuntu, in dist/.
set -eu
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cpu=$(uname -m)
cargo build --release --locked

name="Flint-$version-linux-$cpu"
dir="dist/$name"
rm -rf "$dir"
mkdir -p "$dir/assets/fonts"
cp target/release/flint install.sh README.md CHANGELOG.md "$dir"
cp assets/flint.png assets/flint.desktop "$dir/assets"
cp assets/fonts/*LICENSE* assets/fonts/*OFL* "$dir/assets/fonts"
tar -C dist --owner=0 --group=0 -czf "dist/$name.tar.gz" "$name"

command -v dpkg-deb > /dev/null || exit 0
arch=$(dpkg --print-architecture)
root=dist/deb
rm -rf "$root"
install -Dm755 target/release/flint "$root/usr/bin/flint"
install -Dm644 assets/flint.desktop "$root/usr/share/applications/flint.desktop"
install -Dm644 assets/flint.png "$root/usr/share/icons/hicolor/256x256/apps/flint.png"
install -d "$root/usr/share/doc/flint" "$root/DEBIAN"
install -m644 README.md CHANGELOG.md assets/fonts/*LICENSE* assets/fonts/*OFL* "$root/usr/share/doc/flint"
# Most libraries are looked for when Flint starts, so tools cannot tell which ones it needs.
cat > "$root/DEBIAN/control" <<END
Package: flint-notes
Version: $version
Architecture: $arch
Maintainer: justwitchcraft <justwitchcraft@users.noreply.github.com>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: libc6 (>= 2.35), libgcc-s1, libfontconfig1, libwayland-client0, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libx11-xcb1, libxcursor1, libxi6, libegl1, libgl1, libvulkan1
Recommends: mesa-vulkan-drivers, xdg-desktop-portal, xdg-utils
Section: editors
Priority: optional
Homepage: https://github.com/justwitchcraft/Flint
Description: Minimalist, local-first Markdown notes
 Flint opens a plain folder of Markdown files, including an existing
 Obsidian vault, and needs no account or import.
END
dpkg-deb --root-owner-group -Zxz --build "$root" "dist/flint_${version}_$arch.deb"

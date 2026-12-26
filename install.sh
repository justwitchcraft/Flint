#!/bin/sh
# Builds Flint and installs it for the current user. No root needed.
set -eu
cd "$(dirname "$0")"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
bin="$HOME/.local/bin"
cargo build --release
install -Dm755 target/release/flint "$bin/flint"
install -Dm644 assets/flint.png "$data/icons/hicolor/256x256/apps/flint.png"
install -Dm644 assets/flint.desktop "$data/applications/flint.desktop"
# Launchers do not always search ~/.local/bin, so use the full path.
sed -i "s|^Exec=flint|Exec=\"$bin/flint\"|" "$data/applications/flint.desktop"
echo "Installed $bin/flint"

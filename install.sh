#!/bin/sh
# Installs Flint for the current user, and builds it first if it is not here yet. No root needed.
set -eu
cd "$(dirname "$0")"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
bin="$HOME/.local/bin"
flint=./flint
if [ ! -f "$flint" ]; then
    cargo build --release
    flint=target/release/flint
fi
install -Dm755 "$flint" "$bin/flint"
install -Dm644 assets/flint.png "$data/icons/hicolor/256x256/apps/flint.png"
install -Dm644 assets/flint.desktop "$data/applications/flint.desktop"
# Launchers do not always search ~/.local/bin, so use the full path.
sed -i "s|^Exec=flint|Exec=\"$bin/flint\"|" "$data/applications/flint.desktop"
echo "Installed $bin/flint"

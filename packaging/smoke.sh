#!/bin/sh
# Lets a finished program write into a note, without a window: smoke.sh PROGRAM
set -eu
dir=$(mktemp -d)
mkdir -p "$dir/config/flint" "$dir/notes"
notes="$dir/notes"
# Programs for Windows know nothing about the paths of this shell.
if command -v cygpath > /dev/null; then
    notes=$(cygpath -m "$notes")
    XDG_CONFIG_HOME=$(cygpath -w "$dir/config")
    XDG_STATE_HOME=$(cygpath -w "$dir/state")
else
    XDG_CONFIG_HOME="$dir/config"
    XDG_STATE_HOME="$dir/state"
fi
export XDG_CONFIG_HOME XDG_STATE_HOME
printf '{"vault": "%s"}' "$notes" > "$dir/config/flint/config.json"
"$1" --help | grep -q "flint add"
"$1" add "Buy soil"
echo "Water the beans" | "$1" add
grep -rq "Buy soil" "$dir/notes"
grep -rq "Water the beans" "$dir/notes"
rm -r "$dir"
echo "$1 works"

#!/bin/sh
# Interactive Apple Silicon preview. Only scan the folder chosen in Finder.
set -eu
cd "$(dirname "$0")/.."
bin="$PWD/target/aarch64-apple-darwin/release/phlow"
if [ ! -x "$bin" ]; then
    echo "Build the Mac preview first with qa/macos.sh --build-only." >&2
    exit 1
fi
music=$(osascript -e 'POSIX path of (choose folder with prompt "Choose a music folder for Phlow")') || exit 0
[ -d "$music" ] || exit 1
profile="$HOME/Library/Application Support/Phlow Preview"
export XDG_CONFIG_HOME="$profile/config" XDG_STATE_HOME="$profile/state"
exec "$bin" --library "$music" --data "$profile/data"

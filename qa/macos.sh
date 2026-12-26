#!/bin/sh
# A silent Apple Silicon preview. Run --pack on the development machine to
# include the synthetic library and uncommitted Rust sources in one archive.
# --live checks only the live pictures (docs/live-pictures.md) and takes a minute after the build.
# --scenes runs the two live listening scenes and the Sleeve for under 4 minutes after the build.
set -eu
cd "$(dirname "$0")/.."

case "${1:-}" in
    --pack)
        mkdir -p qa/out
        stage=$(mktemp -d "$PWD/qa/out/mac-pack.XXXXXXXX")
        trap 'rm -rf "$stage"' EXIT
        src="$stage/phlow-macos"
        mkdir -p "$src/qa" "$src/packaging"
        cp Cargo.toml Cargo.lock "$src/"
        cp -R crates vendor "$src/"
        cp qa/macos.sh qa/library.py qa/live-mac.py qa/scene.py qa/scene-mac.py "$src/qa/"
        cp "packaging/Phlow Music.command" packaging/codegen.toml "$src/packaging/"
        python3 qa/library.py "$src/qa/music" 40 240
        tar --owner=0 --group=0 --numeric-owner -czf "$stage/preview.tar.gz" -C "$stage" phlow-macos
        mv "$stage/preview.tar.gz" qa/out/phlow-macos.tar.gz
        echo "Created $PWD/qa/out/phlow-macos.tar.gz"
        exit 0
        ;;
    --live)
        # Before anything that can fail, so that there is always a folder to send back.
        results="$PWD/qa/out/live-mac"
        rm -rf "$results"
        mkdir -p "$results"
        trap : INT
        status=0
        python3 qa/live-mac.py "${CARGO_TARGET_DIR:-"$PWD/target"}" "$results" || status=$?
        [ -e "$results/verdict.txt" ] || echo "qa/live-mac.py did not run, exit code $status." | tee "$results/verdict.txt"
        echo "Please send back this folder: $results"
        exit "$status"
        ;;
    --scenes)
        results="$PWD/qa/out/scene-mac"
        rm -rf "$results"
        mkdir -p "$results"
        trap : INT
        status=0
        python3 qa/scene-mac.py "${CARGO_TARGET_DIR:-"$PWD/target"}" "$results" || status=$?
        [ -e "$results/verdict.txt" ] || echo "qa/scene-mac.py did not run, exit code $status." | tee "$results/verdict.txt"
        echo "Please send back this folder: $results"
        exit "$status"
        ;;
    --build-only|--smoke|"") ;;
    *) echo "Usage: qa/macos.sh [--pack | --build-only | --smoke | --live | --scenes]" >&2; exit 2 ;;
esac

if [ "$(uname -s)" != Darwin ] || [ "$(uname -m)" != arm64 ]; then
    echo "Build this preview on an Apple Silicon Mac in a native arm64 shell." >&2
    exit 1
fi

sw_vers
xcrun --sdk macosx --show-sdk-path
rustc -vV
target=aarch64-apple-darwin
out=${CARGO_TARGET_DIR:-"$PWD/target"}
# A window can report ready even when GPUI was built with NoopTextSystem.
if ! cargo tree --locked -p phlow-app --target "$target" -e normal,build --prefix none --format '{p} {f}' |
    grep -E '^gpui_platform_macos .*[ ,]font-kit([ ,]|$)' >/dev/null; then
    echo "Missing GPUI macOS text support. Check the font-kit feature." >&2
    exit 1
fi
cargo --config packaging/codegen.toml build --locked --target "$target" --target-dir "$out" --release -p phlow-app --bin phlow
bin="$out/$target/release/phlow"
if [ "${1:-}" = --build-only ]; then
    echo "Built $bin"
    exit 0
fi

run=$(mktemp -d "${TMPDIR:-/tmp}/phlow.XXXXXXXX")
pid=
stop_preview() {
    if [ -n "$pid" ]; then
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
        pid=
    fi
}
trap 'stop_preview; rm -rf "$run"' EXIT
trap 'exit 1' HUP INT TERM
mkdir -p "$run/home" "$run/data"
music="$PWD/qa/music"
if [ ! -d "$music" ]; then
    music="$run/music"
    python3 qa/library.py "$music" 40 240
fi

export HOME="$run/home" XDG_CONFIG_HOME="$run/config" XDG_DATA_HOME="$run/data"
export XDG_STATE_HOME="$run/state" PHLOW_MUTE=1
mode=${1:-}
set -- --mute --library "$music" --width 1100 --height 700
for finish in glass flat; do
    if [ "$mode" != --smoke ]; then
        echo "Testing $finish with 40 albums and 240 songs. Close the window to continue."
        "$bin" "$@" --data "$run/data" --finish "$finish"
        continue
    fi

    # A pose stays open after reporting. Stop only the process started here.
    log="$run/$finish.log"
    "$bin" "$@" --data "$run/data-$finish" --finish "$finish" --pose songs >"$log" 2>&1 &
    pid=$!
    remaining=60
    while [ "$remaining" -gt 0 ] && kill -0 "$pid" 2>/dev/null && ! grep -q '^phlow: pose-ready songs ' "$log"; do
        sleep 1
        remaining=$((remaining - 1))
    done
    cat "$log"
    if ! kill -0 "$pid" 2>/dev/null ||
        ! grep -q '^scanned: 240 added, 0 updated, 0 gone, 0 as before$' "$log" ||
        ! grep -q '^phlow: pose-ready songs ' "$log"; then
        echo "Phlow did not reach a populated $finish window within 60 seconds." >&2
        exit 1
    fi
    stop_preview
done

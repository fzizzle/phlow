#!/usr/bin/env bash
# qa/shoot.sh POSE W H [NAME]
#
# Launches the release `phlow` muted against an isolated copy of a library,
# with a temporary config and data folder, floats and sizes its window on the
# niri session, waits for the app's own `pose-ready POSE WxH` line (printed
# after paint), captures the window's client area with `grim -g` into
# qa/out/NAME.png (default POSE-W.png) and closes the window.
#
# Poses: `rest`; `hint` (Albums focused as if by Tab), and `hint-artist`,
# `hint-append`, `hint-title`, `hint-song`, `hint-strip` and `hint-letter` for
# the controls under the cover (`hint-title` needs a title that is cut off, as
# at 420 wide: without one it reports no pose-ready); `focus` (the cover stack focused as if by Tab);
# `long-title` (the album with the longest title in front, and the song with the
# longest one in the deck); `first` and `last` (the ends of the stack); `fling`
# and `scrub` (ten seconds of flicks, or of sweeps along the colour strip, then
# its frame times are printed; use a library of a few hundred albums).
#
# Poses of the deck, all with another record in front than the one that plays:
# `playing`, `paused`, `muted`, `seeking` and `volume` (the pointer holds the
# rail; a window without a volume rail just plays), `error` (the file is not
# there), `skipped` (nor is the file before the song that plays), `no-sound` (no
# sound server), and `fling-playing` (`fling` while a song plays). They need songs of more than a minute, so not the fixtures. Their sound
# is muted as always, and goes to a null sink in a PipeWire of their own: the
# session's graph never sees the app.
#
# Poses of the artists: `artists` (the directory), `artists-focus`,
# `artists-scrolled`, `artists-long` (the longest name), `artists-playing`;
# `artist` (the records of the artist with the most of them), `artist-focus`,
# `artist-playing`; and `fling-artists`. Of the table: `songs`, `songs-focus`,
# `songs-scrolled`, `songs-sorted` (by year and title), `songs-playing`,
# `fling-songs`, and `scrub-songs` (the thumb dragged from end to end).
#
# Poses of the listening view and of the queue over the deck, while a song
# plays: `listening` and `queue`, each with `-focus`, `-scrolled` and `-end`
# (nothing comes after the song); `fling-queue` (flicks of 10,000 entries beside
# the record) and `fling-under-queue` (flicks of the covers under the sheet).
#
# Poses of search: `search:WORDS` types them (`search` alone `the`; give a NAME for
# the picture), `search-last:WORDS` has the last row chosen, `search-none`
# finds nothing; `fling-under-search` (flicks of the covers under the results)
# and `type-search` (types into the field and prints the time from each key to
# the frame that shows what it finds).
#
# `keys` is the sheet of shortcuts, with nothing playing. `keys-focus` has the
# keyboard's ring on its button, `keys-scrolled` shows the middle of its rows in a
# window too low for them, and `keys-queue` has it over the open queue.
#
# `experiments` has the panel of the experiments open.
#
# `tour:POSE` shows POSE and goes with Tab through everything that has the
# keyboard there. Of each stop it keeps the part of the window around it, in
# qa/out/NAME-tour.png, in order and with its name.
#
# Never uses niri's screenshot actions (they replace the clipboard), never
# touches ~/Music or ~/.config/phlow, and hands focus back right after the
# window is placed.
#
# Environment:
#   PHLOW_QA_LIBRARY  library to copy (default: the test fixtures)
#   PHLOW_QA_STATE    optional failure to show: `offline` points the app at a
#                     folder that is not there, `broken` gives it a data folder
#                     it cannot open
#   PHLOW_QA_DATA     a data folder to copy instead of scanning a library, as
#                     written by the `synthetic` example of phlow-library. Its
#                     songs have no files.
#   PHLOW_QA_EXPERIMENTS  the experiments that are on: `all`, or names with
#                     commas between them
#   PHLOW_BIN         binary (default: target/release/phlow)
#   GRIM              grim binary (default: grim on PATH)
#   PHLOW_QA_RESIZE   optional RW RH: after the capture, resize the window,
#                     wait for pose-ready at the new size and capture
#                     qa/out/NAME-RWxRH.png (the resize check)
#   PHLOW_QA_SECONDS  how long to watch the app's CPU time (default: 1)
#   PHLOW_QA_FOCUS    set: the window has the focus while its CPU time is
#                     watched, so that a caret blinks. What is typed meanwhile
#                     goes to it: keep it to a few seconds.
#   PHLOW_QA_THREADS  set: then says for each thread what it uses, over
#                     PHLOW_QA_SECONDS each time: without the focus, with it,
#                     and with the window on a workspace that is not shown
#
# After each capture the app's CPU time per second is printed, of all threads
# and of the window's own: an idle window renders nothing, so it should stay
# near zero, and while a song plays it draws one small frame for each pixel of
# the bar.
set -euo pipefail
cd "$(dirname "$0")/.."

[ $# -ge 3 ] || { echo "usage: qa/shoot.sh POSE W H [NAME]" >&2; exit 2; }
pose=$1 w=$2 h=$3 name=${4:-${1//:/-}-$2}
bin=${PHLOW_BIN:-target/release/phlow}
grim=${GRIM:-grim}
src=${PHLOW_QA_LIBRARY:-crates/phlow-library/tests/fixtures/lib}
command -v "$grim" >/dev/null || { echo "shoot: grim not found (set GRIM=/path/to/grim)" >&2; exit 1; }
[ -x "$bin" ] || { echo "shoot: $bin missing; run cargo build --release -p phlow-app" >&2; exit 1; }

tmp=$(mktemp -d -t phlow-qa.XXXXXX)
pid="" id="" pw="" wp=""
. qa/lib.sh
cleanup() {
  # All of it, also with nobody left to read what is said here.
  set +e
  trap '' PIPE HUP INT TERM
  if [ -n "$id" ]; then niri msg action close-window --id "$id" >/dev/null 2>&1; fi
  if [ -n "$pid" ]; then
    if ! ended "$pid" 60; then
      echo "shoot: app still running 3 s after close" >&2
    elif [ -n "$id" ]; then
      echo "shoot: app exited after its window closed" 2>/dev/null
    fi
    end_child "$pid" "the app"
  fi
  if [ -n "$wp" ]; then end_child "$wp" "its WirePlumber"; fi
  if [ -n "$pw" ]; then end_child "$pw" "its PipeWire"; fi
  rm -rf "$tmp"
}
trap cleanup EXIT
# A reader that went away ("| head -1") ends the run like any other failure:
# without this bash is gone before it can clean up.
trap 'exit 141' PIPE
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

# An isolated copy: the scan reads only this, and the source stays untouched.
if [ -z "${PHLOW_QA_DATA:-}" ]; then cp -r "$src" "$tmp/lib"; fi
mkdir -p "$tmp/config" "$tmp/data-home" "$tmp/data" qa/out
# The user's own fonts are found through the data folder; without them the app
# would be shot in a fallback face.
fonts=${XDG_DATA_HOME:-$HOME/.local/share}/fonts
if [ -d "$fonts" ]; then ln -s "$fonts" "$tmp/data-home/fonts"; fi
lib=$tmp/lib data=$tmp/data
if [ -n "${PHLOW_QA_DATA:-}" ]; then
  # The folder its songs are in is not there, so the scan leaves them alone.
  cp -r "$PHLOW_QA_DATA/." "$data/"
  lib=/synthetic
fi
case ${PHLOW_QA_STATE:-} in
  "") ;;
  offline) lib=$tmp/unplugged ;;
  broken) data=$tmp/not-a-folder; touch "$data" ;;
  *) echo "shoot: unknown PHLOW_QA_STATE" >&2; exit 2 ;;
esac
remote=()
case ${pose#tour:} in
  playing | paused | muted | seeking | volume | error | skipped | *-playing | listening* | queue* | *-queue | *-under-search*)
    start_graph
    remote=(PIPEWIRE_RUNTIME_DIR="$tmp/pw/run" PIPEWIRE_REMOTE="$tmp/pw/run/pipewire-0")
    ;;
  no-sound) remote=(PIPEWIRE_RUNTIME_DIR="$tmp/nowhere" PIPEWIRE_REMOTE="$tmp/nowhere/pipewire-0") ;;
esac
prev=$(niri msg -j focused-window | json 'print(d["id"] if d else "")')

env "${remote[@]}" PHLOW_MUTE=1 XDG_CONFIG_HOME="$tmp/config" XDG_DATA_HOME="$tmp/data-home" \
  "$bin" --mute --pose "$pose" --library "$lib" --data "$data" --width "$w" --height "$h" \
  ${PHLOW_QA_EXPERIMENTS:+--experiments "$PHLOW_QA_EXPERIMENTS"} \
  >"$tmp/out.log" 2>"$tmp/err.log" &
pid=$!

find_window
place_window "$w" "$h" "$prev"

ready=""
for _ in $(seq 1 400); do
  if grep -q "pose-ready $pose ${w}x${h}" "$tmp/out.log"; then ready=1; break; fi
  kill -0 "$pid" 2>/dev/null || break
  sleep 0.05
done
[ -n "$ready" ] || { echo "shoot: no pose-ready $pose ${w}x${h}" >&2; cat "$tmp/out.log" "$tmp/err.log" >&2; exit 1; }
sleep 0.25

# In the session's own graph: a pose that plays must not show up there.
nodes=$(pw-cli ls Node 2>/dev/null | grep -c phlow || true)
private=""
if [ -n "$pw" ]; then private=" private-nodes $("${quiet[@]}" pw-cli ls Node 2>/dev/null | grep -c 'node.name = "phlow"' || true)"; fi
geom=$(client_area)
oh=$(niri msg -j focused-output | json 'print(d["logical"]["height"])')
read -r gy gh < <(echo "$geom" | sed 's/^[0-9]*,\([0-9]*\) [0-9]*x\([0-9]*\)$/\1 \2/')
[ $((gy + gh)) -le "$oh" ] || echo "shoot: warning: window bottom $((gy + gh)) is below the output ($oh)" >&2
out="qa/out/$name.png"
"$grim" -g "$geom" "$out"
if [ "$pose" != "${pose#tour:}" ]; then
  mkdir -p "$tmp/tour"
  seen=0
  # The longest tour takes about ten seconds.
  until=$((SECONDS + 60))
  while ! grep -q "phlow: tour-done" "$tmp/out.log"; do
    kill -0 "$pid" 2>/dev/null || { echo "shoot: the app ended on its tour" >&2; exit 1; }
    [ "$SECONDS" -lt "$until" ] || { echo "shoot: the tour did not end in 60 s, after $seen stops" >&2; exit 1; }
    now=$(grep -c "phlow: stop " "$tmp/out.log" || true)
    if [ "$now" -gt "$seen" ]; then
      seen=$now
      "$grim" -g "$geom" "$(printf '%s/tour/%02d.png' "$tmp" "$seen")"
    fi
    sleep 0.02
  done
  grep "phlow: stop " "$tmp/out.log" >"$tmp/tour/stops"
  cut -d' ' -f3- "$tmp/tour/stops" | sed 's/^/shoot: stop /'
  python3 qa/tour.py "$tmp/tour" "$w" "qa/out/$name-tour.png"
  exit 0
fi
echo "shoot: $out geometry $geom phlow-nodes $nodes$private idle-cpu-ms$(watch_cpu "${PHLOW_QA_FOCUS:-}")"
if [ -n "${PHLOW_QA_THREADS:-}" ]; then watch_threads; fi

if [ -n "${PHLOW_QA_RESIZE:-}" ]; then
  read -r rw rh <<<"$PHLOW_QA_RESIZE"
  t0=$(date +%s%N)
  niri msg action set-window-width --id "$id" "$rw"
  niri msg action set-window-height --id "$id" "$rh"
  ready=""
  for _ in $(seq 1 400); do
    if grep -q "pose-ready $pose ${rw}x${rh}" "$tmp/out.log"; then ready=1; break; fi
    sleep 0.02
  done
  [ -n "$ready" ] || { echo "shoot: no pose-ready after resize to ${rw}x${rh}" >&2; exit 1; }
  settle_ms=$(( ($(date +%s%N) - t0) / 1000000 ))
  sleep 0.25
  geom=$(niri msg -j windows | json "
x=[v for v in d if v['id']==$id][0]['layout']
tx,ty=x['tile_pos_in_workspace_view']; ox,oy=x['window_offset_in_tile']; ww,wh=x['window_size']
print(f'{round(tx+ox)},{round(ty+oy)} {ww}x{wh}')")
  out="qa/out/$name-${rw}x${rh}.png"
  "$grim" -g "$geom" "$out"
  echo "shoot: $out geometry $geom ready-after-resize-ms $settle_ms idle-cpu-ms$(watch_cpu "")"
fi
grep -v "pose-ready" "$tmp/err.log" "$tmp/out.log" 2>/dev/null | sed 's/^/shoot: app: /' | head -20 || true

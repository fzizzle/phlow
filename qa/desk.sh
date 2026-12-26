#!/usr/bin/env bash
# qa/desk.sh [W H]
#
# Runs the release `phlow` as a user would, without a pose, and checks what ties
# it to the desktop: the player on the session bus, the sleep lock, and what it
# remembers between two runs. W and H default to 840 1400.
#
# Nothing of it reaches the desktop but the window. The run has a session bus of
# its own that starts no services, a stand-in for logind on it (qa/logind.py), a
# PipeWire of its own without hardware, and its own config, state, data and
# runtime folders. The app is muted as well.
#
# Writes qa/out/desk-*.png, the introspected player in qa/out/desk-player.txt,
# and one line for each check. Ends with 1 if one failed.
#
# Environment: PHLOW_QA_LIBRARY (required: songs of more than two minutes),
# PHLOW_BIN and GRIM as in qa/shoot.sh; PHLOW_QA_RELEASE, if set, also waits the
# minute after which a pause lets the sleep lock go; PHLOW_QA_STARTS, a number:
# checks nothing, but starts the app so many times after a first one that scans
# the library, and says for each how long its window took, what it uses of a
# processor with nothing playing, without and with the focus (PHLOW_QA_SECONDS,
# of which the second has the keyboard), then while a song plays, and its memory.
set -euo pipefail
cd "$(dirname "$0")/.."
w=${1:-840} h=${2:-1400}
: "${PHLOW_QA_LIBRARY:?a folder with songs of more than two minutes}"

if [ -z "${PHLOW_DESK_TMP:-}" ]; then
  tmp=$(mktemp -d -t phlow-desk.XXXXXX)
  trap 'rm -rf "$tmp"' EXIT
  cat >"$tmp/bus.conf" <<'CONF'
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/>
  </policy>
</busconfig>
CONF
  PHLOW_DESK_TMP=$tmp PHLOW_DESK_LEFT=${DBUS_SESSION_BUS_ADDRESS:-} \
    dbus-run-session --config-file "$tmp/bus.conf" -- "$0" "$w" "$h"
  exit
fi

# ---------------------------------------------------------- on a bus of its own
tmp=$PHLOW_DESK_TMP
bus=${DBUS_SESSION_BUS_ADDRESS:?}
[ "$bus" != "$PHLOW_DESK_LEFT" ] || { echo "desk: still on the bus of the desktop" >&2; exit 1; }
. qa/lib.sh
bin=${PHLOW_BIN:-target/release/phlow} grim=${GRIM:-grim}
pid="" id="" pw="" wp="" logind="" opened="" failed=0
cleanup() {
  set +e
  if [ -n "$id" ]; then niri msg action close-window --id "$id" >/dev/null 2>&1; fi
  if [ -n "$pid" ]; then ended "$pid" 60; end_child "$pid" "the app"; fi
  if [ -n "$opened" ]; then end_child "$opened" "the watcher of windows"; fi
  if [ -n "$logind" ]; then end_child "$logind" "the stand-in for logind"; fi
  if [ -n "$wp" ]; then end_child "$wp" "its WirePlumber"; fi
  if [ -n "$pw" ]; then end_child "$pw" "its PipeWire"; fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

check() { # WHAT FOUND WANTED
  if [ "$2" = "$3" ]; then echo "desk: ok    $1: $2"; else echo "desk: WRONG $1: $2, not $3"; failed=1; fi
}
mkdir -p "$tmp/config" "$tmp/state" "$tmp/data" "$tmp/data-home" qa/out
mkdir -m 700 "$tmp/run"
cp -r "$PHLOW_QA_LIBRARY" "$tmp/lib"
fonts=${XDG_DATA_HOME:-$HOME/.local/share}/fonts
if [ -d "$fonts" ]; then ln -s "$fonts" "$tmp/data-home/fonts"; fi
state=$tmp/state/phlow/state.toml
display=${XDG_RUNTIME_DIR:?}/${WAYLAND_DISPLAY:?}
art=$tmp/run/phlow/art

player=org.mpris.MediaPlayer2.phlow path=/org/mpris/MediaPlayer2
ask() { busctl --address="$bus" "$@"; }
get() { ask get-property $player $path $player_interface "$1" | cut -d' ' -f2- | tr -d '"'; }
player_interface=org.mpris.MediaPlayer2.Player
press() { ask call $player $path $player_interface "$@"; sleep 0.4; }
meta() { ask --json=short get-property $player $path $player_interface Metadata | json "print(d['data'].get('$1',{}).get('data',''))"; }
players() { ask --list --no-legend --acquired list | awk '/org.mpris/ {print $1}' | paste -sd' '; }
locks() { grep -c held "$tmp/logind.log" || true; }
let_go() { grep -c "let go" "$tmp/logind.log" || true; }
shoot() { "$grim" -g "$(client_area)" "qa/out/desk-$1-$w.png"; echo "desk: qa/out/desk-$1-$w.png"; }
start() {
  local prev t0
  prev=$(niri msg -j focused-window | json 'print(d["id"] if d else "")')
  python3 qa/opened.py >"$tmp/opened" &
  opened=$!
  for _ in $(seq 1 100); do grep -q ready "$tmp/opened" && break; sleep 0.02; done
  t0=$(date +%s%N)
  env -u DISPLAY PHLOW_MUTE=1 WAYLAND_DISPLAY="$display" XDG_RUNTIME_DIR="$tmp/run" DBUS_SYSTEM_BUS_ADDRESS="$bus" \
    XDG_CONFIG_HOME="$tmp/config" XDG_STATE_HOME="$tmp/state" XDG_DATA_HOME="$tmp/data-home" \
    PIPEWIRE_RUNTIME_DIR="$tmp/pw/run" PIPEWIRE_REMOTE="$tmp/pw/run/pipewire-0" \
    "$bin" --mute --library "$tmp/lib" --width "$w" --height "$h" >"$tmp/out.log" 2>"$tmp/err.log" &
  pid=$!
  find_window
  echo "desk: a window after $(awk -v t0="$t0" -v pid="$pid" '$2 == pid {printf "%.0f", ($1 - t0) / 1e6}' "$tmp/opened") ms"
  end_child "$opened" "the watcher of windows" || true
  opened=""
  place_window "$w" "$h" "$prev"
  for _ in $(seq 1 100); do [ "$(get PlaybackStatus 2>/dev/null)" = Paused ] && break; sleep 0.05; done
  sleep 1.5
}
leave() {
  local t0
  t0=$(date +%s%N)
  niri msg action close-window --id "$id"
  id=""
  if ended "$pid" 100; then
    echo "desk: gone $(( ($(date +%s%N) - t0) / 1000000 )) ms after its window was closed"
    if wait "$pid"; then :; else echo "desk: WRONG it ended with $?"; failed=1; fi
  else
    echo "desk: WRONG the app runs on 5 s after its window closed"
    failed=1
    end_child "$pid" "the app" || true
  fi
  pid=""
  sed 's/^/desk: app: /' "$tmp/err.log"
}

start_graph
python3 qa/logind.py >"$tmp/logind.log" &
logind=$!
for _ in $(seq 1 100); do grep -q ready "$tmp/logind.log" && break; sleep 0.05; done

if [ -n "${PHLOW_QA_STARTS:-}" ]; then
  for n in $(seq 0 "$PHLOW_QA_STARTS"); do
    start
    # The first scan makes the covers too.
    if [ "$n" = 0 ]; then
      for _ in $(seq 1 100); do
        case $(PHLOW_QA_SECONDS=1 watch_cpu "") in " 0."*) break ;; esac
      done
    fi
    echo "desk: start $n: idle-cpu-ms$(watch_cpu ""), idle-cpu-ms$(watch_cpu yes)"
    press Play
    sleep 1
    echo "desk: start $n: $(get PlaybackStatus), cpu-ms$(watch_cpu "")," \
      "$(awk '/^VmRSS/ {printf "%.0f", $2 / 1024}' "/proc/$pid/status") MiB resident"
    leave
  done
  exit $failed
fi

echo "desk: --- a first run"
start
check "players on the bus" "$(players)" "$player"
ask introspect $player $path >qa/out/desk-player.txt
check "before anything plays" "$(get PlaybackStatus)" Paused
first=$(meta xesam:title)
echo "desk: cued: $first, by $(meta xesam:artist)"
check "sleep locks" "$(locks)" 0
press PlayPause
check "after the Play key" "$(get PlaybackStatus)" Playing
check "sleep locks" "$(locks)/$(let_go)" 1/0
sed 's/^/desk: logind: /' "$tmp/logind.log" | tail -1
cover=$(meta mpris:artUrl) cover=${cover#file://}
check "its cover" "$(file -b --mime-type "$cover") $(stat -c %a "$cover")" "image/jpeg 600"
before=$(get Position); sleep 1
check "it moves" "$([ "$(get Position)" -gt "$before" ] && echo yes)" yes
press Next
check "another song after Next" "$([ "$(meta xesam:title)" != "$first" ] && echo yes)" yes
press Seek x 60000000
check "a minute on" "$([ "$(get Position)" -gt 60000000 ] && echo yes)" yes
shoot playing
press Pause
check "after the Pause key" "$(get PlaybackStatus)" Paused
check "sleep locks, right after it" "$(locks)/$(let_go)" 1/0
if [ -n "${PHLOW_QA_RELEASE:-}" ]; then
  sleep 57
  check "sleep locks, 58 s later" "$(locks)/$(let_go)" 1/0
  sleep 4
  check "sleep locks, 62 s later" "$(locks)/$(let_go)" 1/1
fi
press Play
had=$(let_go)
leave
check "players on the bus" "$(players)" ""
check "covers left" "$(find "$art" -mindepth 1 | wc -l)" 0
sleep 0.2
check "sleep locks let go by the end" "$(( $(let_go) - had ))" 1
sed 's/^/desk: state: /' "$state"

echo "desk: --- a second run, at an artist, muted, after a newer version"
db=$tmp/data-home/phlow/library.db
artist=$(sqlite3 "file:$db?mode=ro" "select id from artist order by id desc limit 1 offset 3")
# The record it was at is gone, so this run ends at another one and has to save
# that: otherwise it would leave the file alone, and what it does not know with it.
gone=999999999
sed -i "/^view\|^album_id\|^artist_id\|^muted/d" "$state"
printf 'view = "artists"\nalbum_id = %s\nartist_id = %s\nmuted = true\nsince = "0.2"\n' "$gone" "$artist" >>"$state"
start
check "its volume on the bus" "$(get Volume)" 0
check "nothing plays" "$(get PlaybackStatus)" Paused
shoot artists
press Play
check "sleep locks" "$(( $(locks) - $(let_go) ))" 1
leave
check "it saved a record that is there" \
  "$(sqlite3 "file:$db?mode=ro" "select count(*) from album where id = $(sed -n 's/^album_id = //p' "$state")")" 1
check "the artist is remembered" "$(sed -n 's/^artist_id = //p' "$state")" "$artist"
check "and what it does not know" "$(sed -n 's/^since = //p' "$state")" '"0.2"'
sed 's/^/desk: state: /' "$state"
exit $failed

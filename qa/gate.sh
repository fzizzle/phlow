#!/usr/bin/env bash
# qa/gate.sh pace POSE SIZE [NAME]
# qa/gate.sh sound [SECONDS]
# qa/gate.sh resize [CHANGES] [SECONDS]
# qa/gate.sh theme
# qa/gate.sh memory SIZE
#
# The checks that need the screen: how evenly frames come,
# sound and scans under a fling, changes of width, the theme file, and memory.
# The libraries come from qa/library.py. Let nothing else run meanwhile.
#
# It opens the release `phlow`, muted, on the last workspace, which is always
# empty, and shows that one. At the end its windows are closed and the workspace
# and the window that had the focus have it again. No other window is touched.
# Config, data and PipeWire are the run's own, as in qa/shoot.sh.
#
# SIZE is WxH (a floating window), `half` (a column of half the screen) or `full`
# (full screen). POSE is one that measures: fling, fling-under-search,
# fling-under-queue, fling-songs, fling-artists and so on, see qa/shoot.sh.
#
#   pace    flings for ten seconds and prints the frames. PASS is 99% of the
#           intervals in 5.75 to 6.75 ms and fewer than 0.5% over 12.5.
#   sound   flings while "Gate Songs" plays into a null sink and the music folder
#           changes every second. Prints underruns, the longest callback and what
#           pw-top counts as errors.
#   resize  flings, changes the width of the column that often, and goes on
#           flinging for so many seconds. Prints memory every 15 s.
#   theme   changes the accent in a theme file ten times and says when it showed.
#   memory  after a fling through a hundred records.
#
# Environment:
#   PHLOW_QA_LIBRARY  required. Read where it is; `sound` changes a copy.
#   PHLOW_QA_DATA     a data folder for that library to copy, so that it need not
#                     be scanned again. If it is not there, the run leaves its own.
#   PHLOW_QA_BESIDE   set: another window is open, a terminal that prints
#   PHLOW_QA_AWAY     set: the window is scrolled off the screen and back first
#   PHLOW_BIN, GRIM   as in qa/shoot.sh
set -euo pipefail
cd "$(dirname "$0")/.."
usage() { sed -n '2,6p' "$0" | cut -c3- >&2; exit 2; }
[ $# -ge 1 ] || usage
gate=$1; shift
: "${PHLOW_QA_LIBRARY:?a library made by qa/library.py}"
bin=${PHLOW_BIN:-target/release/phlow} grim=${GRIM:-grim}
lib=$PHLOW_QA_LIBRARY
tmp=$(mktemp -d -t phlow-gate.XXXXXX)
pid="" id="" pw="" wp="" beside="" changer="" top="" ours=""
. qa/lib.sh

home=$(niri msg -j workspaces | json 'print([w["idx"] for w in d if w["is_focused"]][0])')
was=$(niri msg -j focused-window | json 'print(d["id"] if d else "")')
cleanup() {
  set +e
  trap '' PIPE HUP INT TERM
  if [ -n "$changer" ]; then end_child "$changer" "what changes the music"; fi
  if [ -n "$top" ]; then end_child "$top" "pw-top"; fi
  if [ -n "$id" ]; then niri msg action close-window --id "$id" >/dev/null 2>&1; fi
  if [ -n "$pid" ]; then ended "$pid" 100 || echo "gate: the app runs on 5 s after its window closed"; end_child "$pid" "the app"; fi
  if [ -n "$beside" ]; then end_child "$beside" "the other window"; fi
  if [ -n "$wp" ]; then end_child "$wp" "its WirePlumber"; fi
  if [ -n "$pw" ]; then end_child "$pw" "its PipeWire"; fi
  # Whoever has gone to another workspace meanwhile stays there.
  if [ -n "$ours" ] && [ "$(niri msg -j workspaces | json 'print([w["id"] for w in d if w["is_focused"]][0])')" = "$ours" ]; then
    niri msg action focus-workspace "$home"
    if [ -n "$was" ]; then niri msg action focus-window --id "$was"; fi
  fi
  rm -rf "$tmp"
}
trap cleanup EXIT
trap 'exit 141' PIPE
trap 'exit 130' INT
trap 'exit 143' TERM

mkdir -p "$tmp/config/phlow/themes" "$tmp/data-home" "$tmp/data" qa/out
fonts=${XDG_DATA_HOME:-$HOME/.local/share}/fonts
if [ -d "$fonts" ]; then ln -s "$fonts" "$tmp/data-home/fonts"; fi
if [ -n "${PHLOW_QA_DATA:-}" ] && [ -d "$PHLOW_QA_DATA" ]; then cp -r "$PHLOW_QA_DATA/." "$tmp/data/"; fi

say() { echo "gate: $*"; }
window() { niri msg -j windows | json "print([x for x in d if x['id']==$id][0]['layout']['window_size'])"; }
# launch POSE SIZE SECONDS: with the window in its place before the pose starts.
launch() {
  local pose=$1 size=$2 seconds=$3 w=2560 h=1440 last remote=()
  case $size in *x*) w=${size%x*} h=${size#*x} ;; esac
  last=$(niri msg -j workspaces | json "
o=[w for w in d if w['is_focused']][0]['output']
print(max(w['idx'] for w in d if w['output']==o))")
  niri msg action focus-workspace "$last"
  ours=$(niri msg -j workspaces | json 'print([w["id"] for w in d if w["is_focused"]][0])')
  # Also where nothing plays: somebody may press Play.
  [ -n "$pw" ] || start_graph
  remote=(PIPEWIRE_RUNTIME_DIR="$tmp/pw/run" PIPEWIRE_REMOTE="$tmp/pw/run/pipewire-0")
  env "${remote[@]}" PHLOW_MUTE=1 XDG_CONFIG_HOME="$tmp/config" XDG_DATA_HOME="$tmp/data-home" \
    "$bin" --mute --pose "$pose" --seconds "$seconds" --library "$lib" --data "$tmp/data" --width "$w" --height "$h" \
    >"$tmp/out.log" 2>"$tmp/err.log" &
  pid=$!
  find_window
  case $size in
    half) niri msg action set-window-width --id "$id" "50%" ;;
    full) niri msg action fullscreen-window --id "$id" ;;
    # A floating window cannot be scrolled away, so it is a column then.
    *) if [ -n "${PHLOW_QA_AWAY:-}" ]; then niri msg action set-window-width --id "$id" "$w"; else place_window "$w" "$h" ""; fi ;;
  esac
  if [ -n "${PHLOW_QA_BESIDE:-}${PHLOW_QA_AWAY:-}" ]; then
    kitty --class phlow-qa -o confirm_os_window_close=0 sh -c 'while :; do date +%T.%N; sleep 0.2; done' >/dev/null 2>&1 &
    beside=$!
    for _ in $(seq 1 100); do
      other=$(niri msg -j windows | json "w=[x for x in d if x.get('pid')==$beside]; print(w[0]['id'] if w else '')")
      [ -n "$other" ] && break
      sleep 0.05
    done
    if [ -z "${PHLOW_QA_AWAY:-}" ]; then
      niri msg action move-window-to-floating --id "$other"
      niri msg action set-window-width --id "$other" 700
      niri msg action set-window-height --id "$other" 500
    else
      niri msg action set-window-width --id "$other" "100%"
    fi
  fi
}
# The app has finished its run. $1: seconds to wait for that.
finished() {
  local until=$((SECONDS + $1))
  while ! grep -q "phlow: pose-ready" "$tmp/out.log"; do
    kill -0 "$pid" 2>/dev/null || { say "WRONG: the app ended"; cat "$tmp/out.log" "$tmp/err.log"; exit 1; }
    [ "$SECONDS" -lt "$until" ] || { say "WRONG: no end after $1 s"; cat "$tmp/out.log" "$tmp/err.log"; exit 1; }
    sleep 0.2
  done
}
began() {
  for _ in $(seq 1 1200); do grep -q "flings from here" "$tmp/out.log" && return; sleep 0.05; done
  say "WRONG: the run never began"; cat "$tmp/out.log" "$tmp/err.log"; exit 1
}
picture() { "$grim" -o "$(niri msg -j focused-output | json 'print(d["name"])')" "qa/out/$1.png"; say "qa/out/$1.png"; }
# MiB resident, of that its own, and of the graphics card; ms of its engine.
memory() {
  python3 - "$pid" <<'PY'
import os, sys
pid = sys.argv[1]
kb = {}
for line in open(f"/proc/{pid}/smaps_rollup"):
    parts = line.split()
    if len(parts) == 3 and parts[2] == "kB":
        kb[parts[0]] = int(parts[1])
peak = next(int(l.split()[1]) for l in open(f"/proc/{pid}/status") if l.startswith("VmHWM"))
seen, vram, gtt = set(), 0, 0
for fd in os.listdir(f"/proc/{pid}/fdinfo"):
    try:
        info = dict(l.strip().split(":", 1) for l in open(f"/proc/{pid}/fdinfo/{fd}") if l.startswith("drm-"))
    except OSError:
        continue
    key = (info.get("drm-pdev"), info.get("drm-client-id"))
    if "drm-client-id" not in info or key in seen:
        continue
    seen.add(key)
    size = lambda name: int(info.get(name, "0 KiB").split()[0])
    vram += size("drm-memory-vram")
    gtt += size("drm-memory-gtt")
own = kb["Private_Clean:"] + kb["Private_Dirty:"]
print(f"{kb['Rss:'] / 1024:.0f} MiB resident (most {peak / 1024:.0f}), {own / 1024:.0f} its own; card {vram / 1024:.0f} MiB, shared with it {gtt / 1024:.0f}")
PY
}
leave() {
  niri msg action close-window --id "$id"
  id=""
  if ended "$pid" 100; then wait "$pid" && say "closed, exit 0" || say "WRONG: it ended with $?"; pid=""; else say "WRONG: runs on 5 s after its window closed"; fi
  grep -v "pose-ready\|flings from\|^started\|^scanned" "$tmp/out.log" | sed 's/^/gate: /' || true
  sed 's/^/gate: stderr: /' "$tmp/err.log"
}
keep_data() { if [ -n "${PHLOW_QA_DATA:-}" ] && [ ! -d "$PHLOW_QA_DATA" ]; then cp -r "$tmp/data" "$PHLOW_QA_DATA"; fi; }

case $gate in
  pace)
    [ $# -ge 2 ] || usage
    pose=$1 size=$2 name=${3:-}
    seconds=10
    if [ -n "${PHLOW_QA_AWAY:-}" ]; then seconds=17; fi
    launch "$pose" "$size" "$seconds"
    began
    say "--- $pose, $size, window $(window)${PHLOW_QA_BESIDE:+, beside another}${PHLOW_QA_AWAY:+, after it was away}, load $(cut -d' ' -f1 /proc/loadavg)"
    if [ -n "${PHLOW_QA_AWAY:-}" ]; then
      sleep 1; niri msg action focus-window --id "$other"; sleep 3; niri msg action focus-window --id "$id"
    fi
    finished 120
    # Not before: taking a picture holds up the compositor for some frames.
    if [ -n "$name" ]; then picture "$name"; fi
    keep_data
    leave
    ;;
  sound)
    seconds=${1:-300}
    cp -r "$lib" "$tmp/lib"; lib=$tmp/lib
    start_graph
    "${quiet[@]}" pw-top -b >"$tmp/top" 2>/dev/null &
    top=$!
    launch fling-playing 840x1400 "$seconds"
    began
    # A record comes, its songs get other names, and it goes.
    (
      n=0
      while :; do
        n=$((n + 1))
        from=$(find "$tmp/lib" -mindepth 2 -maxdepth 2 -type d | sort | sed -n "$((n % 400 + 1))p")
        cp -r "$from" "$tmp/lib/new-$n"; sleep 1
        touch "$tmp/lib/new-$n"/*.mp3; sleep 1
        if [ $n -gt 3 ]; then rm -rf "$tmp/lib/new-$((n - 3))"; fi
        sleep 1
      done
    ) &
    changer=$!
    say "--- sound, $seconds s, window $(window), phlow in the desktop's graph: $(pw-cli ls Node 2>/dev/null | grep -c phlow || true)"
    finished $((seconds + 60))
    end_child "$changer" "what changes the music" || true; changer=""
    end_child "$top" "pw-top" || true; top=""
    say "songs started: $(grep -c ^started "$tmp/out.log"), $(grep ^started "$tmp/out.log" | grep -c mp3) MP3 and $(grep ^started "$tmp/out.log" | grep -c flac) FLAC"
    say "scans: $(grep -c ^scanned "$tmp/out.log"), the last: $(grep ^scanned "$tmp/out.log" | tail -1)"
    awk '$NF == "phlow" {n++; if ($9 + 0 > most) most = $9 + 0; last = $0} END {print "gate: pw-top: " n + 0 " looks at the node, most errors " most + 0 "; the last: " last}' "$tmp/top"
    cp "$tmp/top" qa/out/gate-sound-pw-top.txt
    leave
    ;;
  resize)
    changes=${1:-1000} seconds=${2:-600}
    # About nine changes a second.
    launch fling half $((seconds + changes / 8 + 20))
    began
    say "--- resize, $changes changes, then $seconds s; window $(window); $(memory)"
    widths=("33.333%" "50%" "100%" "50%")
    t0=$SECONDS
    for n in $(seq 1 "$changes"); do
      niri msg action set-window-width --id "$id" "${widths[$((n % 4))]}"
      kill -0 "$pid" 2>/dev/null || { say "WRONG: the app ended at change $n"; cat "$tmp/err.log"; exit 1; }
      case $n in 250 | 600 | 999) picture "gate-resize-$n" ;; esac
      if [ $((n % 200)) = 0 ]; then say "$n changes, $((SECONDS - t0)) s, window $(window): $(memory)"; fi
      sleep 0.09
    done
    sleep 1
    picture gate-resize-after
    t0=$SECONDS
    while [ $((SECONDS - t0)) -lt "$seconds" ]; do
      sleep 15
      kill -0 "$pid" 2>/dev/null || { say "WRONG: the app ended"; cat "$tmp/err.log"; exit 1; }
      say "moving for $((SECONDS - t0)) s: $(memory)"
    done
    picture gate-resize-end
    finished 120
    say "at rest: $(memory)"
    leave
    ;;
  theme)
    cp crates/phlow-theme/src/builtin/glass.toml "$tmp/config/phlow/themes/gate.toml"
    sed -i 's/^name = .*/name = "Gate"/' "$tmp/config/phlow/themes/gate.toml"
    echo 'theme = "gate"' >"$tmp/config/phlow/config.toml"
    launch rest 840x1400 10
    finished 60
    sleep 1
    say "--- theme, window $(window)"
    picture gate-theme-before
    accents=("#FF3B30" "#C1F5EC")
    for n in $(seq 0 9); do
      sed "s/^accent = .*/accent = \"${accents[$((n % 2))]}\"/" "$tmp/config/phlow/themes/gate.toml" >"$tmp/next.toml"
      before=$(grep -c "all there" "$tmp/out.log" || true)
      t0=$(date +%s%3N)
      cat "$tmp/next.toml" >"$tmp/config/phlow/themes/gate.toml"
      for _ in $(seq 1 60); do [ "$(grep -c "all there" "$tmp/out.log" || true)" -gt "$before" ] && break; sleep 0.05; done
      grep "^theme: " "$tmp/out.log" | tail -3 | awk -v t0="$t0" '{printf "%s %d ms, ", $2 " " ($3 == "at" ? "" : $3), $NF - t0} END {print ""}' | sed "s/^/gate: change $n: /"
      if [ "$n" = 0 ]; then picture gate-theme-after; fi
      sleep 0.4
    done
    leave
    ;;
  memory)
    size=${1:-840x1400}
    launch fling "$size" 10
    began
    say "--- memory, $(find "$lib" -name '*.mp3' -o -name '*.flac' | wc -l) songs, window $(window)"
    say "before: $(memory)"
    finished 120
    sleep 5
    say "after:  $(memory)"
    say "idle-cpu-ms$(PHLOW_QA_SECONDS=10 watch_cpu "")"
    keep_data
    leave
    ;;
  *) usage ;;
esac

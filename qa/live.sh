#!/usr/bin/env bash
# qa/live.sh CARD WxH@HZ SECONDS [proof options]
# qa/live.sh CARD WxH@HZ SECONDS scene STYLE LIBRARY
# Runs crates/phlow-live/examples/proof.rs on a headless sway of its own, silent and away from
# the screen, and prints what it cost. Build it first:
#   cargo --config packaging/codegen.toml build --release -p phlow-live --example proof
# With `scene` it runs Phlow itself with `--pose scene`, in a sound graph of its own without
# hardware, and holds what it cost against the limits (qa/scene.py). Build phlow-app first, and
# make LIBRARY with qa/listening-fixture.py. STYLE is a listening view: sleeve, still-water, ...
# OUT=DIR  where that run is kept. SLEEVE=DIR[,DIR]  runs of the Sleeve to compare it with.
# FINISH=flat, PHLOW_BIN=FILE.
# CARD   strong (Radeon RX 9070 XT) or weak (Radeon 610M), found by its PCI ids.
# HZ     wlroots gives a headless screen whole milliseconds: 125 is exact, 60 becomes 16 ms.
# gfx_ms is the driver's count from scheduled to finished, so it includes waking the card.
# SHOT=FILE.png  takes a picture near the end; of a scene at the start, which disturbs its numbers.
# RESIZE=2       takes the window from 400x400 to 1600x1000 and back in 40 steps, twice.
# SCALE=2        the scale of the screen. LIVE_TOOLS=DIR  a prefix with bin/sway, swaymsg, grim.
set -euo pipefail
[ $# -ge 3 ] || { sed -n 2,17p "$0" >&2; exit 2; }
cd "$(dirname "$0")/.."
card_name=$1
case $1 in
  strong) id=0x7550 ;;
  weak) id=0x164e ;;
  *) echo "CARD is strong or weak" >&2; exit 2 ;;
esac
# Without "Hz" sway would take its own 60 and say nothing.
mode=${2%Hz}Hz seconds=$3; shift 3
style=
if [ "${1:-}" = scene ]; then
  [ $# -eq 3 ] && [ -d "$3" ] || { echo "scene wants STYLE and LIBRARY" >&2; exit 2; }
  style=$2 library=$(realpath "$3")
fi
node=
for card in /sys/class/drm/card?; do
  if [ "$(cat "$card/device/vendor")" = 0x1002 ] && [ "$(cat "$card/device/device")" = $id ]; then
    node=/dev/dri/$(basename "$card"/device/drm/renderD*) clock=$card/device/pp_dpm_sclk pci=$(basename "$(realpath "$card/device")")
  fi
done
[ -n "$node" ] || { echo "that card is not in this computer" >&2; exit 1; }
proof=${PROOF:-target/release/examples/proof}
[ -z "$style" ] || proof=${PHLOW_BIN:-target/release/phlow}
[ -x "$proof" ] || { echo "$proof is not there: build it first, see the top of this file" >&2; exit 1; }

# The socket's path has to be short, so not below target/.
base=/mnt/data/tests/phlow
[ -d "$base" ] && [ -w "$base" ] || { base=$HOME/.cache; mkdir -p "$base"; }
tmp=$(mktemp -d "$base/live.XXXXXX"); pid= sway= helpers= pw= wp=
tools=(env PATH="${LIVE_TOOLS:+$LIVE_TOOLS/bin:}$PATH" LD_LIBRARY_PATH="${LIVE_TOOLS:+$LIVE_TOOLS/lib}")
end() {
  # Whatever does not go when asked is made to go: nothing may outlive the run.
  for child in $helpers; do pkill -P "$child" 2>/dev/null || true; done
  for child in $helpers $pid $wp $pw $sway; do
    kill "$child" 2>/dev/null || true
    for _ in $(seq 40); do kill -0 "$child" 2>/dev/null || break; sleep .05; done
    kill -9 "$child" 2>/dev/null || true; wait "$child" 2>/dev/null || true
  done
  rm -rf "$tmp"
}
trap end EXIT
trap 'exit 1' HUP INT TERM
fonts=${XDG_DATA_HOME:-$HOME/.local/share}/fonts
unset WAYLAND_DISPLAY WAYLAND_SOCKET DISPLAY SWAYSOCK
mkdir -p "$tmp"/{run,data,config,state,cache}; chmod 700 "$tmp/run"
export XDG_RUNTIME_DIR=$tmp/run XDG_DATA_HOME=$tmp/data XDG_CONFIG_HOME=$tmp/config XDG_STATE_HOME=$tmp/state
export XDG_CACHE_HOME=$tmp/cache XDG_SESSION_TYPE=wayland DBUS_SESSION_BUS_ADDRESS=unix:path=$tmp/no-bus
cat > "$tmp/sway.conf" <<C
output HEADLESS-1 mode $mode scale ${SCALE:-1}
xwayland disable
default_border none
focus_follows_mouse no
seat seat0 hide_cursor 1000
exec sh -c 'echo "\$WAYLAND_DISPLAY \$SWAYSOCK" > "\$XDG_RUNTIME_DIR/socket"'
C
WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=gles2 WLR_RENDER_DRM_DEVICE=$node WLR_HEADLESS_OUTPUTS=1 \
  "${tools[@]}" sway -c "$tmp/sway.conf" > "$tmp/sway.log" 2>&1 &
sway=$!
for _ in $(seq 100); do [ -s "$tmp/run/socket" ] && break; sleep .05; done
[ -s "$tmp/run/socket" ] || { cat "$tmp/sway.log" >&2; exit 1; }
read -r WAYLAND_DISPLAY SWAYSOCK < "$tmp/run/socket"; export WAYLAND_DISPLAY SWAYSOCK

if [ -n "$style" ]; then
  . qa/lib.sh
  start_graph
  if [ -d "$fonts" ]; then ln -s "$fonts" "$tmp/data/fonts"; fi
  size=${mode%@*} hz=${mode#*@}
  out=${OUT:-qa/out/scene/$style-$size-$(date +%H%M%S)}
  mkdir -p "$out"; rm -f "$out"/{out.log,err.log,samples.jsonl,run.json}
  python3 - "$style" "${hz%Hz}" "$size" "$card_name" > "$out/run.json" <<'P'
import json, sys
style, hz, size, card = sys.argv[1:]
# The screen's refresh is a whole number of milliseconds.
print(json.dumps(dict(style=style, card=card, hz=1000 / int(1000 / float(hz)), size=size)))
P
  mkfifo "$tmp/says"
  python3 -u -c 'import sys, time
for line in sys.stdin: print(f"{time.time():.3f} {line}", end="", flush=True)' < "$tmp/says" > "$out/out.log" &
  helpers="$helpers $!"
  GPUI_DEVICE_ID=$id PHLOW_MUTE=1 PIPEWIRE_RUNTIME_DIR="$tmp/pw/run" PIPEWIRE_REMOTE="$tmp/pw/run/pipewire-0" \
    "$proof" --mute --pose scene --seconds "$seconds" --experiments "$style" --finish "${FINISH:-glass}" --library "$library" \
    --data "$tmp/index" --width "${size%x*}" --height "${size#*x}" > "$tmp/says" 2> "$out/err.log" &
  pid=$!
  python3 qa/scene.py sample "$pid" "$pci" "$out/samples.jsonl" &
  helpers="$helpers $!"
  whole=$(awk "BEGIN{print int(4 * (4 * $seconds + 90))}")
  shot=${SHOT:-}
  for _ in $(seq "$whole"); do
    if [ -n "$shot" ] && grep -q 'begin playing' "$out/out.log"; then "${tools[@]}" grim "$shot"; shot=; fi
    if grep -q 'pose-ready scene' "$out/out.log"; then break; fi
    kill -0 "$pid" 2>/dev/null || break
    sleep .25
  done
  grep '^scene:' "$out/err.log" || true
  if ! grep -q 'pose-ready scene' "$out/out.log"; then
    echo "the pose did not come to its end" >&2; tail -20 "$out/out.log" "$out/err.log" >&2; exit 1
  fi
  grep -q "pose-ready scene $size" "$out/out.log" || [ "${SCALE:-1}" != 1 ] || { echo "the window was not $size" >&2; exit 1; }
  echo "$out"
  code=0; python3 -B qa/scene.py judge "$out" ${SLEEVE:+"$SLEEVE"} || code=$?
  exit $code
fi

GPUI_DEVICE_ID=$id "$proof" --seconds "$seconds" "$@" > "$tmp/out" 2> "$tmp/err" &
pid=$!
if [ -n "${RESIZE:-}" ]; then
  (
    window='[app_id="phlow-live-proof"]'
    sleep 1; "${tools[@]}" swaymsg "$window floating enable, resize set 400 400" > /dev/null
    sleep 2
    for _ in $(seq "$RESIZE"); do for i in $(seq 20) $(seq 19 -1 0); do
      "${tools[@]}" swaymsg "$window resize set $((400 + 60 * i)) $((400 + 30 * i))" > /dev/null; sleep .05
    done; done
  ) > /dev/null 2>&1 &
  helpers="$helpers $!"
fi
if [ -n "${SHOT:-}" ]; then
  (sleep "$(awk "BEGIN{print $seconds - .8}")"; "${tools[@]}" grim "$SHOT") > /dev/null 2>&1 &
  helpers="$helpers $!"
fi
measured=0
python3 - "$pid" "$seconds" "$clock" "$tmp/out" <<'P' || measured=$?
import glob, json, os, re, sys, time
pid, seconds, clock, out = int(sys.argv[1]), float(sys.argv[2]), sys.argv[3], sys.argv[4]
tick = os.sysconf("SC_CLK_TCK")
def sample():
    """Graphics time and memory of the process, each client of the card once."""
    clients = {}
    for path in glob.glob(f"/proc/{pid}/fdinfo/*"):
        try: text = open(path).read()
        except OSError: continue
        found = dict(re.findall(r"^(drm-[\w-]+):\s*(\S+)", text, re.M))
        if "drm-client-id" in found: clients[found["drm-pdev"], found["drm-client-id"]] = found
    total = lambda key: sum(int(c.get(key, 0)) for c in clients.values())
    status = open(f"/proc/{pid}/status").read()
    stat = open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()
    kb = lambda key: int(re.search(rf"{key}:\s*(\d+)", status)[1])
    return dict(at=time.monotonic(), gfx=total("drm-engine-gfx"), vram=total("drm-memory-vram") / 1024,
        gtt=total("drm-memory-gtt") / 1024, rss=kb("VmRSS") / 1024, anon=kb("RssAnon") / 1024,
        cpu=(int(stat[11]) + int(stat[12])) / tick, cards=sorted({pdev for pdev, _ in clients}))
def mhz(of):
    now = re.search(r"(\d+)Mhz \*", open(clock.replace("sclk", of)).read())
    return int(now[1]) if now else 0
start, samples, clocks = time.monotonic(), [], []
while time.monotonic() - start < seconds + 3:
    try: samples.append(sample())
    except (OSError, IndexError, TypeError): break
    clocks.append((time.monotonic(), mhz("sclk"), mhz("mclk")))
    time.sleep(.1)
# From 1.5 s after the start, when the window stands and the picture is built, to the end.
steady = [s for s in samples if s["at"] - start >= 1.5 and s["anon"]][:-1]
if len(steady) < 2: sys.exit("the proof ended too early")
a, b = steady[0], steady[-1]; span = b["at"] - a["at"]
rates = [c[1:] for c in clocks if c[0] >= a["at"]]
mean = lambda i: round(sum(r[i] for r in rates) / len(rates))
gfx = (b["gfx"] - a["gfx"]) / 1e6
lines = [line for line in open(out).read().splitlines() if line.startswith("{")]
proof = json.loads(lines[-1]) if lines else {}
result = dict(cards=b["cards"], seconds=round(span, 2), gfx_ms_per_second=round(gfx / span, 3),
    cpu_ms_per_second=round((b["cpu"] - a["cpu"]) / span * 1e3, 1), mean_mhz=mean(0), mean_memory_mhz=mean(1))
if proof.get("median_ms") and proof["frames_after_first_second"] > 10:
    frame = gfx / span * proof["median_ms"] / 1e3
    result["gfx_ms_per_frame"] = round(frame, 4)
for name, s in (("start", a), ("end", b)):
    result |= {f"{key}_mb_{name}": round(s[key], 1) for key in ("vram", "gtt", "rss", "anon")}
result["vram_mb_most"] = round(max(s["vram"] for s in samples), 1)
print(json.dumps(result | proof))
P
for _ in $(seq 40); do kill -0 "$pid" 2>/dev/null || break; sleep .05; done
code=0
if kill -0 "$pid" 2>/dev/null; then echo "it did not end after $seconds s and was stopped" >&2; kill -9 "$pid"; fi
wait "$pid" 2>/dev/null || code=$?; pid=
grep '^live:' "$tmp/out" "$tmp/err" -h || true
grep -v '^live:' "$tmp/err" >&2 || true
echo "exit code $code"
[ $code -ne 0 ] || code=$measured
exit $code

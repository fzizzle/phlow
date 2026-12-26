# What qa/shoot.sh and qa/desk.sh share. Sourced from the root of the repository,
# with `tmp` a folder of the run, `pid` the app and `id` its window.

json() { python3 -c "import json,sys; d=json.load(sys.stdin); $1"; }
# A PipeWire of the app's own with one null sink and no hardware, as in
# crates/phlow-audio/tests/pipewire_sink.rs.
quiet=(env -i PATH="$PATH" HOME="$tmp/pw" XDG_RUNTIME_DIR="$tmp/pw/run" XDG_CONFIG_HOME="$tmp/pw/cfg"
  XDG_STATE_HOME="$tmp/pw/state")
start_graph() {
  mkdir -p "$tmp/pw/run" "$tmp/pw/state" "$tmp/pw/cfg/wireplumber/wireplumber.conf.d"
  cat >"$tmp/pw/graph.conf" <<'CONF'
context.properties = { core.daemon = true core.name = pipewire-0 support.dbus = false }
context.spa-libs = {
    audio.convert.* = audioconvert/libspa-audioconvert
    audio.adapt = audioconvert/libspa-audioconvert
    support.* = support/libspa-support
}
context.modules = [
    { name = libpipewire-module-protocol-native
      args = { sockets = [ { name = "pipewire-0" }, { name = "pipewire-0-manager" } ] } }
    { name = libpipewire-module-metadata }
    { name = libpipewire-module-profiler }
    { name = libpipewire-module-spa-node-factory }
    { name = libpipewire-module-client-node }
    { name = libpipewire-module-access }
    { name = libpipewire-module-adapter }
    { name = libpipewire-module-link-factory }
    { name = libpipewire-module-session-manager }
]
context.objects = [
    { factory = spa-node-factory
      args = { factory.name = support.node.driver node.name = Dummy-Driver node.group = pipewire.dummy
               priority.driver = 20000 } }
    { factory = adapter
      args = { factory.name = support.null-audio-sink node.name = phlow-qa-null node.description = "Phlow QA Null"
               media.class = "Audio/Sink" audio.channels = 2 audio.position = [ FL FR ]
               adapter.auto-port-config = { mode = dsp position = preserve } } }
]
CONF
  cat >"$tmp/pw/cfg/wireplumber/wireplumber.conf.d/99-isolated.conf" <<'CONF'
wireplumber.profiles = {
  main = {
    monitor.alsa = disabled monitor.alsa-midi = disabled monitor.bluez = disabled monitor.bluez-midi = disabled
    monitor.v4l2 = disabled monitor.libcamera = disabled hardware.audio = disabled hardware.bluetooth = disabled
    hardware.video-capture = disabled support.dbus = disabled support.reserve-device = disabled
    support.portal-permissionstore = disabled support.logind = disabled
  }
}
CONF
  "${quiet[@]}" pipewire -c "$tmp/pw/graph.conf" >/dev/null 2>&1 &
  pw=$!
  for _ in $(seq 1 100); do [ -S "$tmp/pw/run/pipewire-0" ] && break; sleep 0.05; done
  "${quiet[@]}" wireplumber >/dev/null 2>&1 &
  wp=$!
  for _ in $(seq 1 160); do
    if "${quiet[@]}" wpctl status 2>/dev/null | grep -q "Phlow QA Null"; then return; fi
    sleep 0.05
  done
  echo "the private PipeWire never came up" >&2
  exit 1
}
# Whether $1 is a child of this run that still runs. Its number alone does not
# say so: once it has ended, it may be somebody else's.
ours() { jobs -pr | grep -qx "$1"; }
# Waits up to $2 twentieths of a second for the child $1 to end.
ended() {
  for _ in $(seq 1 "$2"); do ours "$1" || return 0; sleep 0.05; done
  ! ours "$1"
}
# Ends the child $1: asks it, and after 2 s makes it.
end_child() {
  if ours "$1"; then
    kill "$1" 2>/dev/null
    if ! ended "$1" 40; then
      echo "$2 did not end when asked; killed" >&2
      if ours "$1"; then kill -KILL "$1" 2>/dev/null; fi
      ended "$1" 40 || { echo "$2 ($1) is still there" >&2; return; }
    fi
  fi
  wait "$1" 2>/dev/null
}
# Waits for the window of the app, and sets `id`.
find_window() {
  for _ in $(seq 1 200); do
    id=$(niri msg -j windows | json "w=[x for x in d if x.get('pid')==$pid]; print(w[0]['id'] if w else '')")
    [ -n "$id" ] && break
    sleep 0.05
  done
  [ -n "$id" ] || { echo "no window for pid $pid" >&2; cat "$tmp/err.log" >&2; exit 1; }
}
# Floats the window, makes it $1 x $2 and hands the focus to the window $3.
place_window() {
  local floating scale mx my
  floating=$(niri msg -j windows | json "print([x for x in d if x['id']==$id][0]['is_floating'])")
  [ "$floating" = "True" ] || niri msg action move-window-to-floating --id "$id"
  niri msg action set-window-width --id "$id" "$1"
  niri msg action set-window-height --id "$id" "$2"
  # move-floating-window takes working-area coordinates; the JSON reports view
  # coordinates. Park the tile at the working-area origin to learn the offset.
  niri msg action move-floating-window --id "$id" -x 0 -y 0
  sleep 0.05
  # grim takes whole logical pixels; put the client area just inside the working
  # area at a position whole in both logical and device pixels, so no desktop
  # shows at the edges.
  scale=$(niri msg -j focused-output | json 'print(d["logical"]["scale"])')
  read -r mx my < <(niri msg -j windows | json "
import math
x=[v for v in d if v['id']==$id][0]['layout']; s=$scale
ax,ay=x['tile_pos_in_workspace_view']; ox,oy=x['window_offset_in_tile']
step=next(k for k in range(1,9) if abs(k*s-round(k*s))<1e-6)
snap=lambda v: math.ceil(v/step-1e-6)*step
print(f'{snap(ax+ox)-ox-ax:.6f} {snap(ay+oy)-oy-ay:.6f}')")
  niri msg action move-floating-window --id "$id" -x "$mx" -y "$my"
  # Focus goes straight back; the floating window stays visible above the tiles.
  if [ -n "$3" ]; then niri msg action focus-window --id "$3"; fi
}
# The window without its border, as grim takes it.
client_area() {
  niri msg -j windows | json "
x=[v for v in d if v['id']==$id][0]['layout']
tx,ty=x['tile_pos_in_workspace_view']; ox,oy=x['window_offset_in_tile']; ww,wh=x['window_size']
print(f'{round(tx+ox)},{round(ty+oy)} {ww}x{wh}')
assert abs(tx+ox-round(tx+ox))<0.01 and abs(ty+oy-round(ty+oy))<0.01, (tx+ox,ty+oy)"
}
# What the app uses of a processor, in milliseconds per second over
# PHLOW_QA_SECONDS (1): of all its threads, then of the window's own. With
# anything in $1 its window has the focus meanwhile.
watch_cpu() {
  local all ui before="" still="" focused="" seconds=${PHLOW_QA_SECONDS:-1}
  spent() { cat "$@" 2>/dev/null | awk '{t += $1} END {print t}'; }
  if [ -n "$1" ]; then
    before=$(niri msg -j focused-window | json 'print(d["id"] if d else "")')
    niri msg action focus-window --id "$id"
    sleep 0.2
    focused=" focused"
  fi
  all=$(spent /proc/"$pid"/task/*/schedstat) ui=$(spent "/proc/$pid/schedstat")
  sleep "$seconds"
  all=$(( $(spent /proc/"$pid"/task/*/schedstat) - all )) ui=$(( $(spent "/proc/$pid/schedstat") - ui ))
  if [ -n "$1" ]; then
    # Watched for nothing if the focus went elsewhere meanwhile.
    still=$(niri msg -j focused-window | json 'print(d["id"] if d else "")')
    [ "$still" = "$id" ] || focused=" focus-lost"
    if [ -n "$before" ] && [ "$still" = "$id" ]; then niri msg action focus-window --id "$before"; fi
  fi
  awk "BEGIN {printf \"%s %.1f (window %.1f)\", \"$focused\", $all / 1e6 / $seconds, $ui / 1e6 / $seconds}"
}
# What each thread of the app uses, over PHLOW_QA_SECONDS (1) each: while its
# window is seen without the focus, then with it, then out of sight on a
# workspace that no output shows. It stays there, so this comes last.
watch_threads() {
  local seconds=${PHLOW_QA_SECONDS:-1} before away
  python3 qa/threads.py "$pid" "$seconds" unfocused
  before=$(niri msg -j focused-window | json 'print(d["id"] if d else "")')
  niri msg action focus-window --id "$id"
  sleep 0.3
  python3 qa/threads.py "$pid" "$seconds" focused
  if [ "$(niri msg -j focused-window | json 'print(d["id"] if d else "")')" != "$id" ]; then
    echo "threads: focused: the focus went elsewhere meanwhile"
  elif [ -n "$before" ]; then
    niri msg action focus-window --id "$before"
  fi
  # The last workspace is always an empty one.
  away=$(niri msg -j workspaces | json "
o=[w for w in d if w['is_focused']][0]['output']
w=max((w for w in d if w['output']==o), key=lambda w: w['idx'])
print('' if w['is_active'] else w['idx'])")
  [ -n "$away" ] || { echo "threads: hidden: no workspace out of sight" >&2; return; }
  niri msg action move-window-to-workspace --window-id "$id" --focus false "$away"
  sleep 1
  python3 qa/threads.py "$pid" "$seconds" hidden
}

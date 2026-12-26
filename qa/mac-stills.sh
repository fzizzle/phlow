#!/bin/bash
# qa/mac-stills.sh OUT [NAME...]
#
# Pictures of Phlow on a Mac at 2x, without a window (see examples/stills.rs of
# phlow-ui): no focus, no sound, no clipboard, and nothing of the user's is read.
# The library is made up, and home, settings and database are thrown away.
#
# OUT gets NAME-FINISH-WxH.png. With NAMEs only the pictures whose file name
# begins with one of them are taken. PHLOW_STILLS_JOBS at a time (default: 3).
# PHLOW_STILLS_THEME gives another theme file.
#
# The buttons of the window belong to the system and are in no picture. They
# stand at x 7 to 61 and y 6 to 20, in points; OUT/marked has copies of the
# pictures with that place marked in red.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $# -ge 1 ]] || { sed -n '2,17s/^# \{0,1\}//p' "$0"; exit 2; }
[[ $(uname -s) == Darwin ]] || { echo "Only for a Mac; elsewhere use qa/shoot.sh" >&2; exit 1; }
mkdir -p "$1/marked"
out=$(cd "$1" && pwd)
shift
target=aarch64-apple-darwin
folder=${CARGO_TARGET_DIR:-$PWD/target}
nice -n 10 cargo --config packaging/codegen.toml build --locked --release --target $target --target-dir "$folder" -p phlow-ui --example stills
bin=$folder/$target/release/examples/stills

run=$(mktemp -d "${TMPDIR:-/tmp}/stills.XXXXXXXX")
trap 'rm -rf "$run"' EXIT
python3 qa/library.py "$run/music" 40 240
# One more record, with songs long enough to stand still for a picture and with
# something to hear, which the artwork of Now Playing draws.
python3 - "$run/music/long" <<'P'
import subprocess, sys
from pathlib import Path
from PIL import Image, ImageDraw
out = Path(sys.argv[1])
out.mkdir()
im = Image.new("RGB", (1200, 1200), (32, 74, 92))
d = ImageDraw.Draw(im)
for n, c in enumerate([(236, 150, 84), (222, 92, 84), (128, 58, 98), (44, 38, 76)]):
    d.ellipse((180 + 70 * n, 180 + 70 * n, 1020 - 70 * n, 1020 - 70 * n), fill=c)
im.save(out / "cover.jpg", quality=92)
names = ["Harbour Lights", "Slow Tide", "Copper Wire", "Winter Garden", "Night Ferry", "Paper Moon", "Long Way Down", "Last Train"]
jobs = []
for n, name in enumerate(names):
    f = 110 * 2 ** ((n * 5 % 12) / 12)
    say = (f"0.3*sin(2*PI*{f}*t)*exp(-3*mod(t,0.5))+0.18*sin(2*PI*{f * 3}*t)*(0.5+0.5*sin(t/7))*exp(-6*mod(t,0.25))"
           f"+0.12*sin(2*PI*{f * 12}*t)*gt(mod(t,60),18)*exp(-9*mod(t,0.125))+0.1*(random(0)-0.5)*gt(mod(t,40),12)*exp(-20*mod(t+0.25,0.5))")
    tags = {"title": name, "album": "The Long Record", "artist": "Harbour Trio", "album_artist": "Harbour Trio", "date": "1974", "track": n + 1}
    meta = [x for k, v in tags.items() for x in ("-metadata", f"{k}={v}")]
    jobs.append(subprocess.Popen(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", f"aevalsrc='{say}':s=44100", "-t", str(150 + 17 * n),
                                  "-threads", "1", "-b:a", "96k", *meta, str(out / f"{n + 1:02}.mp3")]))
assert not any([j.wait() for j in jobs])
P

export HOME="$run/home" XDG_CONFIG_HOME="$run/config" XDG_DATA_HOME="$run/share" XDG_STATE_HOME="$run/state" XDG_CACHE_HOME="$run/cache" PHLOW_MUTE=1
mkdir -p "$HOME"
usual=playbar,navigation,search,queue,artists,songs,help,import
wanted=("$@")
list=$run/list
# shot NAME FINISH W H EXPERIMENTS POSE [WHEN...]: one line of the list for xargs.
shot() {
    local name=$1-$2-$3x$4 w
    if [[ ${#wanted[@]} -gt 0 ]]; then
        local hit=
        for w in "${wanted[@]}"; do [[ $name != "$w"* ]] || hit=1; done
        [[ -n $hit ]] || return 0
    fi
    local line="$name $3 $4 $2 $5 $6"
    shift 6
    echo "$line $*" >> "$list"
}
# The size that was asked for, and the one a Mac of 14 inches gives a tall window.
for size in "1100 700" "892 1121"; do
    read -r w h <<< "$size"
    for finish in glass flat; do
        shot albums $finish $w $h $usual rest
        shot songs $finish $w $h $usual songs
        shot settings $finish $w $h $usual settings
        shot seeking $finish $w $h $usual seeking
    done
    shot artists glass $w $h $usual artists-photos
    shot artist glass $w $h $usual artist
    shot listening-plain glass $w $h playbar listening
    for form in sleeve overtones line-by-line; do
        # Awake after the pointer moved; at rest after the 4.2 s that it takes, and the fade.
        shot listening-$form glass $w $h $usual,$form listening \
            wait:1500 move:300,300 wait:400 "save:$out/listening-$form-awake-glass-${w}x$h.png" \
            wait:6500 "save:$out/listening-$form-rest-glass-${w}x$h.png"
    done
done
[[ -s $list ]] || { echo "No picture is called that." >&2; exit 2; }

export bin run out
take() {
    read -r name w h finish experiments pose when <<< "$1"
    local log=$out/$name.log
    # The words of WHEN have no spaces, except where OUT has some.
    local acts=() word
    while [[ -n $when ]]; do
        word=${when%% [a-z]*:*}
        acts+=("$word")
        [[ $when == "$word" ]] && break
        when=${when#"$word" }
    done
    if ! "$bin" "$run/music" "$run/data-$name" "$w" "$h" "$finish" "$experiments" "$pose" "$out/$name.png" ${acts[@]+"${acts[@]}"} > "$log" 2>&1; then
        echo "FAILED $name: $log"
        return 1
    fi
    echo "$name"
}
export -f take
failed=0
tr '\n' '\0' < "$list" | xargs -0 -n 1 -P "${PHLOW_STILLS_JOBS:-3}" bash -c 'take "$1"' _ || failed=1

python3 - "$out" <<'P'
import sys
from pathlib import Path
from PIL import Image, ImageDraw
out = Path(sys.argv[1])
for f in out.glob("*.png"):
    im = Image.open(f).convert("RGB")
    ImageDraw.Draw(im).rectangle((14, 12, 122, 40), outline=(255, 0, 0), width=2)
    im.save(out / "marked" / f.name)
P
exit $failed

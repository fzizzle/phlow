"""What a listening scene costs, for `qa/live.sh CARD WxH@HZ SECONDS scene STYLE LIBRARY`.

qa/scene.py sample PID CARD OUT   writes counters five times a second until PID ends
qa/scene.py judge DIR [SLEEVE]    a table with PASS or FAIL for each limit of the plan

CARD is the PCI address of the graphics card. DIR is what one run left behind: out.log from
`--pose scene`, samples.jsonl and run.json. SLEEVE is a run of the Sleeve on the same card, for
what is compared with it. Several DIRs or SLEEVEs may be joined by commas: each DIR is judged, and
the medians of their watts are compared.
"""
import json
import os
from pathlib import Path
from statistics import median
import re
import sys
import time

# Graphics time a picture and memory on the card, in ms and MB; the memory by view. On a chip
# that shares the memory of the computer both kinds count, against SHARED.
CARDS = {"strong": 1.0, "weak": 5.5}
MEMORY = {"still-water": 60, "painted-wall": 95, "counterpoint": 15}
SHARED = {"still-water": 30, "painted-wall": 50, "counterpoint": 15}
# While songs change.
MOST = {"painted-wall": 140}
CPU, CPU_WEAK = 100, 300
# The weak machine of the plan is taken as so many times slower than this one.
SLOWER = 3
GAP, WORK = 34, 4
RSS, LEFT, WATTS = 15, 5, 10
# Graphics time a second of other programs, in ms: with more, the card's power is not Phlow's.
OTHERS = 1
# The desktop's own compositor, and the one that the run has to itself.
APART = {"niri", "sway of this run"}
MIB = 1024
SPELLS = ("playing", "changes", "awake", "paused", "left")
NOT_MEASURED = "hidden, under a sheet, and the window's thread outside of draw"


def clients(proc, card):
    """Graphics time in ns, and memory on the card and beside it in MB. One client may have many
    descriptors, and each of them says the same."""
    found = {}
    for fd in (proc / "fdinfo").iterdir():
        try:
            info = dict(re.findall(r"^(drm-[\w-]+):\s*(\S+)", fd.read_text(), re.M))
        except (OSError, UnicodeError):
            continue
        if info.get("drm-pdev") == card and "drm-client-id" in info:
            found[info["drm-client-id"]] = info
    total = lambda key: sum(int(c.get(key, 0)) for c in found.values())
    return total("drm-engine-gfx"), total("drm-memory-vram") / MIB, total("drm-memory-gtt") / MIB


def processor(proc):
    """Of all threads, in ns, also of those that have ended: ticks of 10 ms are too coarse only
    for a single sample, not for a spell."""
    fields = (proc / "stat").read_text().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) * 10_000_000


def others(pid, card):
    """Graphics time in ns of every other program on the card that may be looked at."""
    found = {}
    for proc in Path("/proc").iterdir():
        if not proc.name.isdigit() or proc.name == pid:
            continue
        try:
            if not any(os.readlink(fd).startswith("/dev/dri/") for fd in (proc / "fd").iterdir()):
                continue
            name = (proc / "comm").read_text().strip()
            parent = int((proc / "stat").read_text().rsplit(")", 1)[1].split()[1])
            own = name == "sway" and parent == os.getppid()
            if gfx := clients(proc, card)[0]:
                found[f"{name} of this run" if own else f"{name} {proc.name}"] = gfx
        except OSError:
            continue
    return found


def sample(pid, card, out):
    proc, device = Path("/proc") / pid, Path(f"/sys/bus/pci/devices/{card}")

    def says(name, unit):
        """What the card says of itself, if it does."""
        file = next(iter(device.glob(name)), None)
        try:
            return int(file.read_text()) / unit if file else None
        except OSError:
            return None

    turn = 0
    with open(out, "w") as file:
        while True:
            begun = time.monotonic()
            try:
                gfx, vram, gtt = clients(proc, card)
                status = (proc / "status").read_text()
                rss, anon = (int(re.search(rf"{key}:\s*(\d+)", status)[1]) / MIB for key in ("VmRSS", "RssAnon"))
                row = dict(s=time.time(), gfx=gfx, vram=vram, gtt=gtt, cpu=processor(proc), rss=rss, anon=anon,
                           watts=says("hwmon/*/power1_average", 1e6), mhz=says("hwmon/*/freq1_input", 1e6),
                           memory_mhz=says("hwmon/*/freq2_input", 1e6), busy=says("gpu_busy_percent", 1))
                # Looking through all programs takes a while.
                if turn % 5 == 0:
                    row["others"] = others(pid, card)
                turn += 1
            except (OSError, TypeError, IndexError):
                return
            print(json.dumps(row), file=file, flush=True)
            time.sleep(max(0, begun + .2 - time.monotonic()))


def beside(rows):
    """Graphics time in ms a second of each other program, or None if nobody looked."""
    if len(rows) < 2:
        return None
    used, last = {}, rows[0]["others"]
    for row in rows[1:]:
        for name, gfx in row["others"].items():
            used[name] = used.get(name, 0) + max(0, gfx - last.get(name, gfx))
        last = last | row["others"]
    span = rows[-1]["s"] - rows[0]["s"]
    return {name: gfx / 1e6 / span for name, gfx in used.items() if gfx}


def strangers(spell):
    """The same of all that has no business there."""
    found = spell["others"]
    return None if found is None else sum(ms for name, ms in found.items() if name.rsplit(" ", 1)[0] not in APART and name not in APART)


def said_in(text):
    """When each spell began and ended, and what the app said of it. Each line has the time of
    day before it."""
    begun = {}
    for line in text.splitlines():
        at, _, said = line.partition(" ")
        if said.startswith("scene: begin "):
            begun[said.split()[-1]] = float(at)
        elif said.startswith('{"spell"'):
            spell = json.loads(said)
            yield begun[spell["spell"]], float(at), spell


def state_of(moving):
    """"ready" if the picture was there in every spell that shows it, else what it was instead."""
    return next((s["state"] for s in moving if s["state"] != "ready"), "ready")


def wanted_rate(spell):
    """As many pictures a second as the view asked for, less one in fifty."""
    return 980 / spell["every_ms"] if spell["every_ms"] else None


def held_full(moving):
    return all(s["times"] == 1 and s["quality"] == 1 and not s["still"] for s in moving)


def read(folder):
    """The run, and for each spell what the app said and what was measured in it."""
    folder = Path(folder)
    run = json.loads((folder / "run.json").read_text())
    rows = [json.loads(line) for line in (folder / "samples.jsonl").read_text().splitlines()]
    spells = {}
    for begun, ended, spell in said_in((folder / "out.log").read_text()):
        inside = [r for r in rows if begun <= r["s"] <= ended]
        if len(inside) < 2:
            raise ValueError(f"{folder}: no samples in {spell['spell']}")
        a, b = inside[0], inside[-1]
        span = b["s"] - a["s"]
        half = lambda key: median(got) if (got := [r[key] for r in inside if r.get(key) is not None]) else None
        spells[spell["spell"]] = spell | dict(
            gfx=(b["gfx"] - a["gfx"]) / 1e6 / span, cpu=(b["cpu"] - a["cpu"]) / 1e6 / span,
            memory=median(r["vram"] for r in inside), most=max(r["vram"] for r in inside),
            shared_most=max(r["vram"] + r["gtt"] for r in inside),
            shared=median(r["vram"] + r["gtt"] for r in inside), rss=median(r["rss"] for r in inside),
            anon=half("anon"), watts=half("watts"), mhz=half("mhz"), memory_mhz=half("memory_mhz"), busy=half("busy"),
            others=beside([r for r in inside if "others" in r]))
    missing = set(SPELLS) - spells.keys()
    if missing:
        raise ValueError(f"{folder}: the run ended without {', '.join(sorted(missing))}")
    return run, spells


def judge(folders, sleeves=()):
    """Rows of name, value, limit and whether it holds, for the first folder. None: there is
    nothing to compare. A number that the app should have given and did not is a failure."""
    runs = [read(f) for f in folders]
    run, spells = runs[0]
    bases = [read(f)[1] for f in sleeves]
    base = bases[0] if bases else None
    playing, changes, awake, paused, left = (spells[k] for k in SPELLS)
    moving = (playing, changes, awake)
    style, weak = run["style"], run["card"] == "weak"
    rows = []

    def add(name, value, limit, unit="ms", compared=False):
        ok = value <= limit if None not in (value, limit) else None if compared else False
        rows.append((name, value, limit, unit, ok))

    pictures = playing["pictures"]
    rate = pictures / playing["seconds"]
    if style != "sleeve":
        state = state_of(moving)
        rows.append(("the picture is there", state, "ready", "", state == "ready"))
        # GPUI goes on to another card by itself, and says so nowhere.
        rows.append(("this card drew it", playing["gfx"], "> 0", "ms", playing["gfx"] > 0))
        wanted = wanted_rate(playing)
        rows.append(("pictures a second", rate, wanted, "", wanted is not None and rate >= wanted))
        fewest = min(changes["pictures"], awake["pictures"])
        rows.append(("pictures in every other spell", fewest, "> 0", "", fewest > 0))
        add("graphics time a picture, Phlow in all", playing["gfx"] / rate if pictures else None, CARDS[run["card"]])
        add("longest gap while playing", playing["longest_ms"], GAP)
        add("longest gap while songs change", changes["longest_ms"], GAP)
        add("longest draw on the window's thread", max(playing["draw_ms"], changes["draw_ms"]), WORK)
        rows.append(("steps down", max(s["times"] for s in moving), 1, "", held_full(moving)))
    rows.append(("the playbar had gone", playing["rests"], True, "", playing["rests"] is True))
    rows.append(("the playbar was there with somebody there", not awake["rests"], True, "", awake["rests"] is False))
    add("processor a second, playing", playing["cpu"], CPU)
    add(f"the same on a machine {SLOWER} times slower", playing["cpu"] * SLOWER, CPU_WEAK)
    add("processor a second, with the playbar", awake["cpu"], CPU)
    add(f"that on a machine {SLOWER} times slower", awake["cpu"] * SLOWER, CPU_WEAK)
    add("pictures while paused", paused["pictures"], 0, "")
    add("graphics time a second while paused", paused["gfx"], .05)
    add("pictures after leaving", left["pictures"], 0, "")
    add("graphics time a second after leaving", left["gfx"], .05)
    if style != "sleeve":
        key, most, allowed = ("shared", "shared_most", SHARED) if weak else ("memory", "most", MEMORY)
        more = lambda spell, key: spells[spell][key] - base[spell][key] if base else None
        add("memory on the card over the Sleeve", more("playing", key), allowed.get(style), "MB", True)
        if style in MOST:
            add("the most while songs change", more("changes", most), MOST[style], "MB", True)
        add("memory in the app over the Sleeve", more("playing", "rss"), RSS, "MB", True)
        own = [spell["anon"] for spell in (playing, base["playing"])] if base else [None]
        add("its own, without files and drivers", own[0] - own[1] if None not in own else None, None, "MB", True)
        for name, key in (("on the card", key), ("in the app", "rss")):
            add(f"left behind {name}", more("left", key), LEFT, "MB", True)
        watts = lambda runs: [r["playing"]["watts"] for r in runs if r["playing"]["watts"] is not None]
        ours, theirs = watts([s for _, s in runs]), watts(bases)
        if not weak:
            found = [strangers(s["playing"]) for _, s in runs] + [strangers(b["playing"]) for b in bases]
            add("other programs on the card, a second", max((f for f in found if f is not None), default=None), OTHERS, "ms", True)
            add("watts over the Sleeve", median(ours) - median(theirs) if ours and theirs else None, WATTS, "W", True)
    return rows


def main(folders, sleeves=""):
    folders, sleeves = ([Path(f) for f in names.split(",") if f] for names in (folders, sleeves))
    run_of = lambda folder: json.loads((folder / "run.json").read_text())
    place = lambda run: (run["card"], run["size"], run["hz"])
    of, good = run_of(folders[0]), True
    for folder in folders[1:]:
        if (run_of(folder)["style"], place(run_of(folder))) != (of["style"], place(of)):
            sys.exit(f"{folder}: not the same view, card, size and rate as {folders[0]}")
    for sleeve in sleeves:
        base = run_of(sleeve)
        if base["style"] != "sleeve" or place(base) != place(of):
            sys.exit(f"{sleeve}: not a run of the Sleeve on the same card, in the same size and rate")
    show = lambda v: "-" if v is None else f"{v:.2f}" if isinstance(v, float) else str(v)
    for folder in folders:
        rows = judge([folder] + [f for f in folders if f != folder], sleeves)
        if len(folders) > 1:
            print(folder)
        for name, value, limit, unit, ok in rows:
            verdict = "  - " if ok is None else "PASS" if ok else "FAIL"
            print(f"{verdict}  {name:<44} {show(value):>9} of {show(limit):>7} {unit}")
        spell = read(folder)[1]["playing"]
        clocks = [f"{show(spell[key])} {unit}" for key, unit in (("watts", "W"), ("mhz", "MHz"), ("memory_mhz", "MHz memory"), ("busy", "% busy"))]
        users = [f"{name} {ms:.1f} ms/s" for name, ms in sorted((spell["others"] or {}).items(), key=lambda u: -u[1])]
        print(f"the card while playing: {', '.join(clocks + users)}")
        good = good and all(row[4] is not False for row in rows)
    open_rows = [row[0] for row in rows if row[4] is None]
    if open_rows and not sleeves:
        print(f"not compared with the Sleeve: {', '.join(open_rows)}")
    elif open_rows:
        print(f"without a limit or a number: {', '.join(open_rows)}")
    print(f"not measured here: {NOT_MEASURED}")
    return good


if __name__ == "__main__":
    action, *args = sys.argv[1:]
    if action == "sample":
        sample(*args)
    elif action == "judge":
        sys.exit(0 if main(*args) else 1)
    else:
        sys.exit(__doc__)

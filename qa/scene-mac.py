"""Runs the two live listening scenes and the Sleeve on a Mac, measures them and says whether
they passed. Called by qa/macos.sh --scenes, which names the folder to send back.

    python3 qa/scene-mac.py TARGET_DIR RESULTS

Only what macOS and Python bring. The music is made up here and thrown away with the profile.
The judgement is checked on any computer by qa/scene-mac-test.py.
"""
import contextlib, ctypes, importlib.util, json, math, os, platform, random, re, signal, struct
import subprocess, sys, tempfile, threading, time, traceback, wave, zlib
from pathlib import Path
from statistics import median

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import library, scene


def beside(name, file):
    spec = importlib.util.spec_from_file_location(name, HERE / file)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


live = beside("live_mac", "live-mac.py")

# Name, the view, the small window or the large one, and the seconds of each spell. A run takes
# about OVERHEAD + 4 x spell, so that the four together stay under BUDGET.
RUNS = [
    ("sleeve", "sleeve", False, 6),
    ("lake", "still-water", False, 6),
    ("wall", "painted-wall", False, 6),
    ("wall-smallest", "painted-wall", True, 4),
]
OVERHEAD = 33
# Seconds with a window open, all runs together, and how long one may be later than planned.
BUDGET = 240
GRACE = 14
# Between two looks at the program.
POLL = .25
# Seconds to read what is about to happen.
PAUSE = 4
# Seconds of waiting for the Mac to cool, all together, and between two looks.
COOLING = 300
LOOK = 15
SMALLEST = (320, 400)
# The window's thread a picture, in ms: docs/live-pictures.md.
HOLD = .3
SEEN = {
    "sleeve": "the plain cover view (the Sleeve)",
    "still-water": "Still Water: the cover standing on a lake",
    "painted-wall": "Painted Wall: the record painted in thick strokes",
}
QUESTIONS = {
    "lake": "In the lake run, did water move under the cover? Type y or n, then Enter: ",
    "wall": "In the wall run, did thick paint strokes fill the window and move? Type y or n, then Enter: ",
}
NOT_MEASURED = "graphics time a picture and a second (macOS does not tell it to the program)"


# --- What only a Mac can say. The test stands in for each of these.

class Size(ctypes.Structure):
    _fields_ = [("x", ctypes.c_double), ("y", ctypes.c_double), ("w", ctypes.c_double), ("h", ctypes.c_double)]


def graphics():
    return ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")


def screen():
    """The main screen in points, or None."""
    try:
        cg = graphics()
        cg.CGMainDisplayID.restype = ctypes.c_uint32
        cg.CGDisplayBounds.argtypes, cg.CGDisplayBounds.restype = [ctypes.c_uint32], Size
        bounds = cg.CGDisplayBounds(cg.CGMainDisplayID())
        return (int(bounds.w), int(bounds.h)) if bounds.w > 0 else None
    except (OSError, AttributeError):
        return None


def thermal_state():
    """NSProcessInfo's: 0 nominal, 1 fair, 2 serious, 3 critical. None if it cannot be read."""
    try:
        ctypes.CDLL("/System/Library/Frameworks/Foundation.framework/Foundation")
        objc = ctypes.CDLL("/usr/lib/libobjc.A.dylib")
        for find in (objc.objc_getClass, objc.sel_registerName):
            find.argtypes, find.restype = [ctypes.c_char_p], ctypes.c_void_p
        address = ctypes.cast(objc.objc_msgSend, ctypes.c_void_p).value
        send = ctypes.CFUNCTYPE(ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p)(address)
        info = send(objc.objc_getClass(b"NSProcessInfo"), objc.sel_registerName(b"processInfo"))
        return send(info, objc.sel_registerName(b"thermalState")) or 0
    except (OSError, AttributeError):
        return None


def window_of(pid):
    """The number of the program's window, which macOS tells without a permission."""
    try:
        cg = graphics()
        cf = ctypes.CDLL("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
        pointer = ctypes.c_void_p
        cg.CGWindowListCopyWindowInfo.argtypes, cg.CGWindowListCopyWindowInfo.restype = [ctypes.c_uint32] * 2, pointer
        cf.CFArrayGetCount.argtypes, cf.CFArrayGetCount.restype = [pointer], ctypes.c_long
        cf.CFArrayGetValueAtIndex.argtypes, cf.CFArrayGetValueAtIndex.restype = [pointer, ctypes.c_long], pointer
        cf.CFDictionaryGetValue.argtypes, cf.CFDictionaryGetValue.restype = [pointer, pointer], pointer
        cf.CFNumberGetValue.argtypes = [pointer, ctypes.c_long, pointer]
        cf.CFRelease.argtypes = [pointer]
        key = lambda name: pointer.in_dll(cg, name)
        windows = cg.CGWindowListCopyWindowInfo(1, 0)  # those on the screen
        if not windows:
            return None

        def number(window, name):
            value, held = ctypes.c_int64(), cf.CFDictionaryGetValue(window, key(name))
            return value.value if held and cf.CFNumberGetValue(held, 4, ctypes.byref(value)) else None

        try:
            for i in range(cf.CFArrayGetCount(windows)):
                window = cf.CFArrayGetValueAtIndex(windows, i)
                if number(window, "kCGWindowOwnerPID") == pid and number(window, "kCGWindowLayer") == 0:
                    return number(window, "kCGWindowNumber")
        finally:
            cf.CFRelease(windows)
    except (OSError, AttributeError, ValueError):
        pass
    return None


def memory(pid):
    """Footprint and resident memory in MB, without stopping the program as `footprint` may."""
    try:
        libproc = ctypes.CDLL("/usr/lib/libproc.dylib")
        usage = (ctypes.c_uint64 * 64)()
        if libproc.proc_pid_rusage(pid, 2, usage) != 0:
            return None, None
        # rusage_info_v2: the resident size and the footprint, after a uuid of two words.
        return usage[9] / 1024**2, usage[8] / 1024**2
    except (OSError, AttributeError):
        return None, None


# --- The music.

def png(path, size, seed):
    """A cover: rings of its own colours on a graded ground."""
    rng = random.Random(seed)
    color = lambda: bytes(rng.randrange(20, 236) for _ in range(3))
    top, bottom, rings = color(), color(), [color() for _ in range(3)]
    cx, cy = rng.randrange(size // 4, 3 * size // 4), rng.randrange(size // 4, 3 * size // 4)
    lines = []
    for y in range(size):
        line = bytearray(bytes((a * (size - y) + b * y) // size for a, b in zip(top, bottom)) * size)
        for i, ring in enumerate(rings):
            radius = size * (.42 - .12 * i)
            if abs(y - cy) < radius:
                half = int(math.sqrt(radius**2 - (y - cy) ** 2))
                left, right = max(0, cx - half), min(size, cx + half)
                line[3 * left:3 * right] = ring * (right - left)
        lines.append(b"\0" + bytes(line))
    chunk = lambda kind, body: struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))
    head = struct.pack(">IIBBBBB", size, size, 8, 2, 0, 0, 0)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(b"".join(lines), 6)) + chunk(b"IEND", b""))


def bars(rate):
    """Four bars of a beat with chords, as 16-bit samples: something for the pictures to follow."""
    rng, beat, made = random.Random(7), .625, []
    for root in (110, 87.3, 130.8, 98):
        tones = [2 * math.pi * root * f / rate for f in (1, 2, 2.5, 3)]
        samples = []
        for n in range(int(4 * beat * rate)):
            t = n / rate
            since = t % beat
            value = .16 * sum(math.sin(turn * n) for turn in tones) * math.exp(-1.5 * since)
            value += .5 * math.sin(2 * math.pi * (50 * since + 3 * (1 - math.exp(-30 * since)))) * math.exp(-9 * since)
            value += .12 * (rng.random() - .5) * math.exp(-30 * ((t + beat / 2) % beat))
            samples.append(int(30000 * math.tanh(value)))
        made.append(struct.pack(f"<{len(samples)}h", *samples))
    return made


def make_library(root, songs=(6,) + (1,) * 11, seconds=65, size=1024):
    """One record of several songs and others of one, all long enough for the pose."""
    rate, made = 44100, bars(44100)
    number = 0
    for record, count in enumerate(songs):
        folder = root / f"{record:02}"
        folder.mkdir(parents=True)
        png(folder / "cover.png", size, record)
        # The one with several songs sorts last, so that the pose does not find it in front.
        name = record - 1
        artist = f"{library.FIRST[name]} {library.SECOND[name]}"
        for track in range(1, count + 1):
            turn = number % len(made)
            body = b"".join(made[turn:] + made[:turn])
            body = (body * (seconds * rate * 2 // len(body) + 1))[: seconds * rate * 2]
            path = folder / f"{track:02}.wav"
            with wave.open(str(path), "wb") as out:
                out.setparams((1, 2, rate, 0, "NONE", ""))
                out.writeframes(body)
            tag = library.tag(f"{library.WORDS[number]} {library.WORDS[number + 9]}", f"{library.WORDS[record + 20]} Record", artist, 2000 + record, track)
            data = path.read_bytes() + b"id3 " + struct.pack("<I", len(tag)) + tag + b"\0" * (len(tag) % 2)
            path.write_bytes(data[:4] + struct.pack("<I", len(data) - 8) + data[8:])
            number += 1


# --- The runs.

def hot():
    """Why the Mac is too warm to measure, or an empty string."""
    why = []
    state = thermal_state()
    if state is not None and state >= 2:
        why.append("macOS calls its heat " + ("serious" if state == 2 else "critical"))
    therm = live.output(["pmset", "-g", "therm"])
    limit = re.search(r"CPU_Speed_Limit\s*=\s*(\d+)", therm)
    if limit and int(limit[1]) < 100:
        why.append(f"the processor is limited to {limit[1]}%")
    if re.search(r"(?i)(thermal|performance) warning level\s*[=:]?\s*[1-9]", therm):
        why.append("pmset has a thermal or performance warning")
    return ", ".join(why)


def cool(waited, log):
    """Waits while the Mac is hot. The seconds waited so far, or None after too long."""
    while why := hot():
        log.append(f"waited while {why}")
        if waited >= COOLING:
            return None
        print(f"The Mac is hot ({why}). Waiting {LOOK} s; no window is open.", flush=True)
        time.sleep(LOOK)
        waited += LOOK
    return waited


def processor(pid):
    """Processor time so far in ms, or None. A Mac's ps counts in hundredths of a second; in
    whole seconds, as elsewhere, a spell's share would be 0 or far too much."""
    text = live.output(["ps", "-o", "time=", "-p", str(pid)]).strip()
    if "." not in text:
        return None
    try:
        total = 0.0
        for part in text.replace("-", ":").split(":"):
            total = total * 60 + float(part)
        return total * 1000
    except ValueError:
        return None


def run(binary, music, work, results, name, style, size, seconds, limit, picture):
    """One window from start to end, at most `limit` seconds. What was measured."""
    profile = work / name
    env = dict(os.environ, PHLOW_MUTE="1")
    for key, folder in (("HOME", "home"), ("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "share"), ("XDG_STATE_HOME", "state")):
        (profile / folder).mkdir(parents=True)
        env[key] = str(profile / folder)
    command = [binary, "--mute", "--pose", "scene", "--seconds", str(seconds), "--experiments", style, "--library", str(music)]
    command += ["--data", str(profile / "index"), "--width", str(size[0]), "--height", str(size[1])]
    said, samples, taken = [], [], None
    child, since = None, time.monotonic()
    try:
        with (results / f"{name}.err.txt").open("w") as errors:
            child = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=errors, env=env, text=True, errors="replace")

        def listen():
            with (results / f"{name}.out.log").open("w") as kept:
                for line in child.stdout:
                    said.append(f"{time.time():.3f} {line.rstrip()}")
                    print(said[-1], file=kept, flush=True)

        reader = threading.Thread(target=listen, daemon=True)
        reader.start()
        ended = "it did not finish in time and was stopped"
        while time.monotonic() - since < limit:
            footprint, rss = memory(child.pid)
            cpu = processor(child.pid)
            samples.append(dict(s=time.time(), cpu=cpu, footprint=footprint, rss=rss))
            if any("pose-ready scene" in line for line in said):
                ended = ""
                break
            if child.poll() is not None:
                reader.join(2)
                ended = "" if any("pose-ready scene" in line for line in said) else f"it ended by itself, exit code {child.returncode}"
                break
            # With the playbar there, where a late picture is not counted against it.
            if picture and taken is None and any("scene: begin awake" in line for line in said):
                number = window_of(child.pid)
                taken = False
                if number:
                    live.output(["screencapture", "-x", "-o", "-l", str(number), str(results / f"{name}.png")])
                    taken = (results / f"{name}.png").exists()
            time.sleep(POLL)
    finally:
        if child:
            child.kill()
            child.wait()
    reader.join(2)
    open_for = time.monotonic() - since
    lines = "\n".join(said)
    shown = re.search(r"pose-ready scene (\d+x\d+)", lines)
    spells = {}
    with contextlib.suppress(KeyError, ValueError):
        for begun, finish, spell in scene.said_in(lines):
            inside = [r for r in samples if begun <= r["s"] <= finish]
            got = lambda key: [r[key] for r in inside if r[key] is not None]
            cpu = [(r["s"], r["cpu"]) for r in inside if r["cpu"] is not None]
            spell["cpu"] = (cpu[-1][1] - cpu[0][1]) / (cpu[-1][0] - cpu[0][0]) if len(cpu) > 1 else None
            spell["footprint"] = median(got("footprint")) if got("footprint") else None
            spell["footprint_most"] = max(got("footprint"), default=None)
            spell["rss"] = median(got("rss")) if got("rss") else None
            spells[spell["spell"]] = spell
    errors = (results / f"{name}.err.txt").read_text(errors="replace").splitlines()
    return dict(
        style=style, asked=f"{size[0]}x{size[1]}", window=shown and shown[1], ended=ended,
        open_for=round(open_for, 1), spells=spells, errors=errors, picture=bool(taken),
    )


# --- The judgement.

def rows_of(name, result, base):
    """Rows of what, value, limit, unit, whether it holds (None: not measured) and whose limit."""
    rows = []
    style, spells = result["style"], result["spells"]

    def add(what, value, limit, unit, whose, ok=None, timing=False):
        if value is None or limit is None:
            ok = None
        elif ok is None:
            ok = value <= limit
        rows.append(dict(run=name, what=what, value=value, limit=limit, unit=unit, ok=ok, whose=whose, timing=timing))

    add("the run came to its end", result["ended"] or "yes", "yes", "", "", not result["ended"])
    missing = [s for s in scene.SPELLS if s not in spells]
    if missing:
        add(f"spells {', '.join(missing)}", None, "given", "", "")
        return rows
    playing, changes, awake, paused, left = (spells[s] for s in scene.SPELLS)
    moving = (playing, changes, awake)
    linux, proof = "Linux limit", "set with the proof, Linux and Mac"
    if style != "sleeve":
        state = scene.state_of(moving)
        add("the scene was shown, not the Sleeve", state, "ready", "", linux, state == "ready")
        rate = playing["pictures"] / playing["seconds"]
        wanted = scene.wanted_rate(playing)
        add("pictures a second while playing", rate, wanted, "", linux, wanted is not None and rate >= wanted, timing=True)
        fewest = min(changes["pictures"], awake["pictures"])
        add("pictures in every other spell", fewest, "> 0", "", linux, fewest > 0)
        add("longest gap while playing", playing["longest_ms"], scene.GAP, "ms", linux, timing=True)
        add("longest gap while songs change", changes["longest_ms"], scene.GAP, "ms", linux, timing=True)
        longest = max(playing["draw_ms"], changes["draw_ms"]) if playing["pictures"] else None
        add("longest draw on the window's thread", longest, scene.WORK, "ms", linux, timing=True)
        add("draw a picture, 99% within (the drawing only)", playing.get("draw_p99_ms"), HOLD, "ms", proof, timing=True)
        add("steps down", max(s["times"] for s in moving), 1, "", linux, scene.held_full(moving), timing=True)
    add("the playbar had gone", playing["rests"], True, "", linux, playing["rests"] is True)
    add("the playbar was there with somebody there", not awake["rests"], True, "", linux, awake["rests"] is False)
    add("processor time a second, playing", playing["cpu"], scene.CPU, "ms", linux, timing=True)
    add("processor time a second, with the playbar", awake["cpu"], scene.CPU, "ms", linux, timing=True)
    add("pictures while paused", paused["pictures"], 0, "", linux)
    add("pictures after leaving", left["pictures"], 0, "", linux)
    if style != "sleeve" and base is not None:
        # One footprint holds what Linux counts apart, so the two limits are added.
        summed = "Linux limits for the card (shared memory) and the app, added"

        def over(spell, key):
            ours, theirs = spells[spell][key], base["spells"].get(spell, {}).get(key)
            return None if ours is None or theirs is None else ours - theirs

        add("memory over the Sleeve, footprint", over("playing", "footprint"), scene.SHARED[style] + scene.RSS, "MB", summed)
        if style in scene.MOST:
            add("the most while songs change over the Sleeve", over("changes", "footprint_most"), scene.MOST[style] + scene.RSS, "MB", summed)
        add("left behind after leaving, footprint", over("left", "footprint"), scene.LEFT, "MB", linux)
    return rows


def judge(results, answers, notes, slow):
    """Whether it passed, and the whole verdict. `results` is what `run` gave, by name."""
    base = results.get("sleeve")
    rows = []
    for name, *_ in RUNS:
        result = results.get(name)
        if result is None:
            rows.append(dict(run=name, what="the run", value=None, limit="done", unit="", ok=None, whose="", timing=False))
            continue
        small = result["asked"] == f"{SMALLEST[0]}x{SMALLEST[1]}"
        rows += rows_of(name, result, None if small or name == "sleeve" else base or {"spells": {}})

    wrong = [f"{r['run']}: {r['what']}" for r in rows if r["ok"] is False and not (slow and r["timing"])]
    wrong += [f"{name}: the person did not see it" for name, answer in answers.items() if answer == "n"]
    unsure = [f"{r['run']}: {r['what']}" for r in rows if r["ok"] is None]
    if slow:
        unsure += [f"{r['run']}: {r['what']}" for r in rows if r["ok"] is False and r["timing"]]
    seen = [name for name in QUESTIONS if name in results and not results[name]["picture"] and answers.get(name) != "y"]
    unsure += [f"{name}: no picture and nobody said what it showed" for name in seen if answers.get(name) != "n"]

    if wrong:
        verdict = "The scenes did not pass: " + "; ".join(wrong) + "."
    elif unsure:
        verdict = "Not decided: " + "; ".join(unsure) + "."
    else:
        verdict = "The scenes passed what can be measured on this Mac."

    show = lambda v: "-" if v is None else f"{v:.2f}" if isinstance(v, float) else str(v)
    lines = [verdict, f"Not measured here: {NOT_MEASURED}.", ""]
    if slow:
        lines[2:2] = [f"Timing decides nothing in this state: {slow}."]
    for name, result in results.items():
        lines.append(f"{name}: window {result['window'] or 'size not said'} (asked {result['asked']}), open {result['open_for']} s")
        for spell in ("playing", "changes"):
            said = result["spells"].get(spell)
            if said and result["style"] != "sleeve":
                lines.append(f"  {spell}: {said['pictures'] / said['seconds']:.1f} pictures a second, longest gap {show(said['longest_ms'])} ms, "
                             f"draw median {show(said.get('draw_median_ms'))}, longest {show(said['draw_ms'])} ms")
        for spell, said in result["spells"].items():
            lines.append(f"  {spell}: processor {show(said['cpu'])} ms a second, footprint {show(said['footprint'])} MB, resident {show(said['rss'])} MB")
        for row in (r for r in rows if r["run"] == name):
            word = "----" if row["ok"] is None else "PASS" if row["ok"] else "FAIL"
            whose = f"  [{row['whose']}]" if row["whose"] else ""
            lines.append(f"  {word}  {row['what']}: {show(row['value']) if row['ok'] is not None else 'not measured'} of {show(row['limit'])} {row['unit']}{whose}")
        said = [line for line in result["errors"] if re.match(r"(scene|live):|ERROR|.*panicked", line)]
        lines.append(f"  error output: {len(result['errors'])} lines in {name}.err.txt" + "".join(f"\n    {line}" for line in said[:5]))
        lines.append("")
    lines += notes
    return verdict.startswith("The scenes passed"), "\n".join(lines)


def check(target_dir, folder):
    if (platform.system(), platform.machine()) != ("Darwin", "arm64"):
        return False, "The scenes did not run: this needs an Apple Silicon Mac and a Terminal that is not under Rosetta."
    print("Please connect the charger and turn Low Power Mode off. No setting is changed.")
    with (folder / "build.txt").open("w") as kept:
        # The same build as --build-only, which also reads CARGO_TARGET_DIR and CARGO_BUILD_JOBS.
        built = live.tee(["sh", str(HERE / "macos.sh"), "--build-only"], kept)
    if built != 0:
        return False, f"The scenes did not pass: the build failed with exit code {built}. See build.txt."
    binary = str(Path(target_dir).resolve() / live.TRIPLE / "release/phlow")
    pictures, size = live.may_record(), screen()
    notes, answers, results, heat = [], {}, {}, []
    if size is None:
        size = (1440, 900)
        notes.append("The screen's size could not be read; the large window was asked as 1440x900.")
    # Below the menu bar; macOS makes it fit if this is still too tall.
    large = (size[0], size[1] - 40)
    low = bool(re.search(r"lowpowermode\s+1", live.output(["pmset", "-g"])))
    if thermal_state() is None:
        notes.append("macOS did not say how warm it is; only pmset was asked.")
    with tempfile.TemporaryDirectory(prefix="phlow-scenes.") as work:
        work = Path(work)
        print(f"\n{len(RUNS)} windows follow, one after the other, {BUDGET // 60} minutes at most.")
        print("Making a music library of its own ...", flush=True)
        make_library(work / "music")
        awake = None
        with contextlib.suppress(OSError):
            awake = subprocess.Popen(["caffeinate", "-d", "-w", str(os.getpid())])
        try:
            used, waited = 0.0, 0
            for i, (name, style, small, seconds) in enumerate(RUNS, 1):
                waited = cool(waited, heat)
                if waited is None:
                    notes.append(f"Given up: the Mac stayed hot for {COOLING // 60} minutes of waiting. Run it again when it is cool.")
                    print(notes[-1])
                    break
                expected = OVERHEAD + 4 * seconds
                left = BUDGET - used
                if left < expected:
                    notes.append(f"{name} was left out: {left:.0f} s of the {BUDGET} s with a window were left.")
                    continue
                window = SMALLEST if small else large
                print(
                    f"\nRun {i} of {len(RUNS)}, about {expected} s: {SEEN[style]}, in {'the smallest' if small else 'a large'} window.\n"
                    "Songs change ten times, the playbar comes back, it pauses, then it goes back to the albums. No sound.\n"
                    "Leave the Mac alone and the window uncovered.",
                    flush=True,
                )
                time.sleep(PAUSE)
                results[name] = run(binary, work / "music", work, folder, name, style, window, seconds, min(expected + GRACE, left), pictures and not small)
                used += results[name]["open_for"]
                (folder / "results.json").write_text(json.dumps(results, indent=1) + "\n")
            # A run that ends hot was measured hot.
            after = hot()
            if after:
                heat.append(f"after the last run {after}")
        finally:
            if awake:
                awake.kill()
                awake.wait()
    for name, question in QUESTIONS.items():
        if name not in results or results[name]["picture"]:
            continue
        for _ in range(3):
            typed = live.ask(question)
            answer = {"y": "y", "yes": "y", "n": "n", "no": "n"}.get(typed)
            if answer or typed is None:
                break
        if answer:
            answers[name] = answer
    if not pictures:
        notes.append("No pictures: this Terminal may not record the screen, and it was not asked to.")
    notes += sorted(set(heat))
    if answers:
        notes.append("Answers: " + ", ".join(f"{name} {answer}" for name, answer in answers.items()) + ".")
    slow = ["Low Power Mode was on"] if low else []
    slow += ["the Mac was hot"] if any(line.startswith("after") for line in heat) else []
    return judge(results, answers, notes, " and ".join(slow))


def stop(*_):
    raise KeyboardInterrupt


def main():
    target_dir, folder = sys.argv[1], Path(sys.argv[2]).resolve()
    for number in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(number, stop)
    try:
        passed, verdict = check(target_dir, folder)
    except KeyboardInterrupt:
        passed, verdict = False, "The scenes did not pass: the run was stopped."
    except Exception:
        passed, verdict = False, f"The scenes did not pass: the script broke.\n{traceback.format_exc()}"
    (folder / "verdict.txt").write_text(verdict + "\n")
    print(f"\n{verdict}")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())

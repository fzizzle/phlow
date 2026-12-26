"""Builds the live picture's proof on a Mac, runs it and says whether it passed.
Called by qa/macos.sh --live, which names the folder to send back.

    python3 qa/live-mac.py TARGET_DIR RESULTS

The judgement is checked on any computer by qa/live-mac-test.py.
"""
import ctypes, json, platform, re, subprocess, sys, time, traceback
from pathlib import Path

TRIPLE = "aarch64-apple-darwin"
# Name, the proof's options, its seconds, when to take a picture and when to measure the memory.
# The pace of "moving" is judged, so nothing else happens during it.
RUNS = [
    ("moving", ["--pace", "1"], 10, None, []),
    ("still", ["--still"], 10, 3, []),
    ("broken", ["--fail"], 10, None, []),
    ("leaving", ["--leave", "5"], 12, 3, [4, 9]),
    ("bare", ["--bare", "--leave", "5"], 12, None, [4, 9]),
]
# Seconds to read what is about to happen.
PAUSE = 4
QUESTION = (
    "In the FIRST window: did a colour gradient of blue, green and olive fill the whole window and\n"
    "move slowly, and were a square of orange and cream rings, two lines of white text and a dark bar\n"
    "at the bottom drawn on top of it? Type y or n, then Enter: "
)


def ask(text):
    """The line that was typed, or None if nobody can type."""
    try:
        return input(text).strip().lower()
    except EOFError:
        print()
        return None


def output(command):
    """What a command prints, or why it did not run."""
    try:
        done = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=30)
        return done.stdout
    except (OSError, subprocess.TimeoutExpired) as error:
        return f"{command[0]} did not run: {error}\n"


def may_record(request=False):
    """Whether macOS lets this Terminal take pictures of other windows. `request` has it ask."""
    try:
        graphics = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
        call = graphics.CGRequestScreenCaptureAccess if request else graphics.CGPreflightScreenCaptureAccess
    except (OSError, AttributeError):
        return False
    call.restype = ctypes.c_bool
    return call()


def prepare():
    """What only the person at the Mac can do, before the long build."""
    print("Please connect the charger and turn Low Power Mode off.")
    if re.search(r"lowpowermode\s+1", output(["pmset", "-g"])):
        ask("Low Power Mode is on. Turn it off in System Settings, Battery, then press Enter: ")
    if not may_record() and not may_record(request=True):
        ask(
            "Terminal may not take pictures of the windows yet. Allow it in System Settings, Privacy & Security,\n"
            "Screen & System Audio Recording, and run this again. Or press Enter to go on without pictures: "
        )


def build(target_dir, results):
    """Cargo's exit code. All that it says is shown and kept."""
    command = ["cargo", "--config", "packaging/codegen.toml", "build", "--locked", "--target", TRIPLE, "--target-dir", target_dir, "--release"]
    command += ["-p", "phlow-live", "--example", "proof"]
    with (results / "build.txt").open("w") as kept:
        for about in (["sw_vers"], ["uname", "-m"], ["xcrun", "--sdk", "macosx", "--show-sdk-path"], ["rustc", "-vV"]):
            kept.write(output(about))
        kept.flush()
        return tee(command, kept)


def tee(command, kept):
    """Runs a command, shows what it says and keeps it. Its exit code."""
    try:
        child = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
    except OSError as error:
        kept.write(f"{command[0]} did not run: {error}\n")
        print(f"{command[0]} did not run: {error}")
        return 127
    with child:
        for line in child.stdout:
            print(line, end="", flush=True)
            kept.write(line)
    return child.returncode


def megabytes(text):
    """The footprint in what `footprint` prints."""
    found = re.search(r"Footprint:\s*([\d.]+)\s*([KMG]?)B", text)
    return found and round(float(found[1]) * {"": 1 / 1024**2, "K": 1 / 1024, "M": 1, "G": 1024}[found[2]], 1)


def memory(pid):
    footprint = output(["footprint", str(pid)])
    ps = output(["ps", "-o", "rss=,time=", "-p", str(pid)]).split()
    return {
        "footprint_mb": megabytes(footprint),
        "rss_mb": round(int(ps[0]) / 1024, 1) if ps and ps[0].isdigit() else None,
        "processor_time": ps[1] if len(ps) == 2 else None,
    }


def run(proof, results, name, options, seconds, picture_at, memory_at, pictures):
    """One window from start to end."""
    said = results / f"{name}.txt"
    samples = []
    with said.open("w") as out:
        child = subprocess.Popen([proof, "--seconds", str(seconds), *options], stdout=out, stderr=subprocess.STDOUT)
        try:
            number, end = None, time.monotonic() + 20
            while not number and child.poll() is None and time.monotonic() < end:
                time.sleep(0.02)
                number = re.search(r"^live: window (\d+)$", said.read_text(errors="replace"), re.M)
            start = time.monotonic()
            for at in sorted(memory_at + ([picture_at] if picture_at else [])):
                time.sleep(max(0, start + at - time.monotonic()))
                if child.poll() is not None:
                    break
                if at in memory_at:
                    samples.append({"at": at, **memory(child.pid)})
                elif pictures and number:
                    output(["screencapture", "-x", "-o", "-l", number[1], str(results / f"{name}.png")])
            code = child.wait(timeout=seconds + 20)
        except subprocess.TimeoutExpired:
            code = "none, it had to be stopped"
        finally:
            child.kill()
            child.wait()
    lines = said.read_text(errors="replace").splitlines()
    numbers = [json.loads(line) for line in lines if line.startswith("{")]
    numbers = numbers[-1] if numbers else {}
    result = {"code": code, "said": [line for line in lines if line.startswith("live:")], "memory": samples, "numbers": numbers}
    (results / f"{name}.json").write_text(json.dumps(result, indent=1) + "\n")
    print(f"{name}: {json.dumps(numbers)}")
    return result


def slowed(runs):
    """Why GPUI may have shown fewer frames than the screen can, or an empty list."""
    seen = lambda key: {state for run in runs.values() for state in run["numbers"].get(key, [])}
    slow = ["Low Power Mode was on"] if "LowPower" in seen("power_modes") else []
    return slow + [f"the Mac was hot ({state})" for state in ("Serious", "Critical") if state in seen("thermal_states")]


def faults(name, run):
    """What is wrong with a run, as sentences. The pace is judged by `pace`."""
    code, said, numbers = run["code"], run["said"], run["numbers"]
    if code != 0:
        yield f"exit code {code}"
    if not numbers:
        yield "it gave no numbers"
        return
    after, failed = numbers["frames_after_first_second"], [line for line in said if line.startswith("live: failed")]
    if name == "broken":
        if len(failed) != 1:
            yield f"{len(failed)} lines say that it failed, not 1"
        if after < 200:
            yield f"frames after the first second: {after}, so the window stood still"
        return
    yield from failed
    if name == "bare":
        return
    if "live: ready" not in said:
        yield "the picture was never ready"
    hold = max(numbers["hold_building_ms"], numbers["hold_after_longest_ms"] or 0)
    if hold > 4:
        yield f"the window's thread was held for {hold} ms"
    if name == "still" and after > 5:
        yield f"{after} frames although it stood still"


def pace(numbers):
    """What is wrong with the pace of the moving picture."""
    if not numbers:
        return
    if abs(numbers["aim_ms"] - 1000 / 120) > 0.05:
        yield f"the screen gives a picture every {numbers['aim_ms']} ms, not every 8.33"
    if numbers["p99_off_aim_ms"] is None or numbers["p99_off_aim_ms"] > 1:
        yield f"99% of the pictures come within {numbers['p99_off_aim_ms']} ms, not within 1"


def judge(built, runs, answer, missing):
    """Whether it passed, and the whole verdict."""
    if built != 0:
        return False, f"Live pictures did not pass: the build failed with exit code {built}. See build.txt."
    wrong = [f"{name}: {fault}" for name, run in runs.items() for fault in faults(name, run)]
    late = list(pace(runs["moving"]["numbers"]))
    other_screen = abs(runs["moving"]["numbers"].get("aim_ms", 1000 / 120) - 1000 / 120) > 0.05
    slow = slowed(runs)
    if answer == "n":
        wrong.insert(0, "the first window did not show what it should")
    if late and not slow and not other_screen:
        wrong += [f"moving: {fault}" for fault in late]
    if wrong:
        verdict = "Live pictures did not pass: " + "; ".join(wrong) + "."
    elif answer != "y":
        verdict = "Not decided: nobody said whether the first window showed the picture."
    elif late:
        verdict = f"Not decided: {'; '.join(late)}. Run it again on the Mac's own 120 Hz screen, cool and without Low Power Mode."
    else:
        verdict = "Live pictures passed on this Mac."
    lines = [verdict, f"The answer about the first window: {answer or 'none'}."]
    if slow:
        lines.append(f"GPUI shows fewer frames in this state: {'; '.join(slow)}.")
    states = sorted({state for run in runs.values() for state in run["numbers"].get("thermal_states", [])} - {"Nominal"})
    if states:
        lines.append(f"Heat of the Mac other than normal: {', '.join(states)}.")
    if "still" in runs and runs["still"]["numbers"]:
        lines.append(f"Frames while it stood still: {runs['still']['numbers']['frames_after_first_second']} (up to 5 are fine).")
    lines.append(f"Missing pictures: {', '.join(missing) or 'none'}.")
    lines += remembered(runs)
    return verdict.startswith("Live pictures passed"), "\n".join(lines)


def remembered(runs):
    """The memory before and after the picture was taken away, beside a window that never had one."""
    for key, what in (("footprint_mb", "Footprint"), ("rss_mb", "Resident memory")):
        values = {name: [sample[key] for sample in runs[name]["memory"]] for name in ("leaving", "bare")}
        if any(len(list_) != 2 or None in list_ for list_ in values.values()):
            yield f"{what}: not measured{' (the command footprint gave nothing)' if key == 'footprint_mb' else ''}."
            continue
        (with_it, after), (bare, bare_after) = values["leaving"], values["bare"]
        yield (
            f"{what}: {with_it} MB with the picture, {after} MB 4 s after it went; "
            f"{bare} and {bare_after} MB without one, so {after - bare_after:+.1f} MB stayed."
        )


def check(target_dir, results):
    if (platform.system(), platform.machine()) != ("Darwin", "arm64"):
        return False, "Live pictures did not run: this needs an Apple Silicon Mac and a Terminal that is not under Rosetta."
    prepare()
    built = build(target_dir, results)
    if built != 0:
        return judge(built, {}, None, [])
    pictures = may_record()
    print(
        "\nFive windows open one after the other and take about a minute. Leave the Mac alone and the windows uncovered.\n"
        "Look at the FIRST one: you will be asked what it showed. The second stands still, and in the others the\n"
        "gradient is missing or goes away on purpose.\n"
    )
    time.sleep(PAUSE)
    proof = str(Path(target_dir) / TRIPLE / "release/examples/proof")
    runs = {name: run(proof, results, name, *rest, pictures) for name, *rest in RUNS}
    answer = None
    for _ in range(3):
        typed = ask(QUESTION)
        answer = {"y": "y", "yes": "y", "n": "n", "no": "n"}.get(typed)
        if answer or typed is None:
            break
    missing = [f"{name}.png" for name, _, _, at, _ in RUNS if at and not (results / f"{name}.png").exists()]
    return judge(built, runs, answer, missing)


def main():
    target_dir, results = sys.argv[1], Path(sys.argv[2])
    try:
        passed, verdict = check(target_dir, results)
    except KeyboardInterrupt:
        passed, verdict = False, "Live pictures did not pass: the run was stopped."
    except Exception:
        passed, verdict = False, f"Live pictures did not pass: the script broke.\n{traceback.format_exc()}"
    (results / "verdict.txt").write_text(verdict + "\n")
    print(f"\n{verdict}")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())

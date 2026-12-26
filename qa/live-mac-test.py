"""The judgement of qa/live-mac.py with made-up results: python3 qa/live-mac-test.py

Runs the whole script with stand-ins for cargo, the proof and the tools of a Mac.
"""
import contextlib, importlib.util, io, os, sys, tempfile, unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).parent
PROOF = '''#!/usr/bin/env python3
import json, os, sys, time
case, args = os.environ["CASE"], sys.argv
print("live: window 7", flush=True)
time.sleep(float(args[args.index("--seconds") + 1]))
fail, still, bare = "--fail" in args, "--still" in args, "--bare" in args
if fail: print("live: failed proof: no such name")
elif not bare: print("live: ready")
low, frames = case == "low power", 270 if case == "low power" else 1080
if still: frames = 2
if fail and case == "frozen": frames = 1
print(json.dumps(dict(frames=frames + 9, frames_after_first_second=frames, aim_ms=8.333, p99_off_aim_ms=25.1 if low else 0.4,
    hold_building_ms=0.1, hold_after_longest_ms=0.3, power_modes=["LowPower" if low else "Normal"], thermal_states=["Nominal"])))
'''
TOOLS = {
    "cargo": 'echo "cargo $*"; echo "   Compiling phlow-live"; [ "$CASE" != "failed build" ] || { echo "error: no linker"; exit 101; }',
    "rustc": "echo rustc 1.0",
    "sw_vers": "echo ProductName: macOS",
    "xcrun": "echo /sdk",
    "pmset": "echo ' lowpowermode         0'",
    "screencapture": '[ "$CASE" = "no picture" ] || echo picture > "$5"',
    "footprint": '[ "$CASE" != "no footprint" ] || exit 1; echo "proof [$1]: 64-bit    Footprint: 61 MB (16384 bytes per page)"',
}


def program(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    path.chmod(0o755)


class Judgement(unittest.TestCase):
    def run_case(self, case, typed):
        """The exit code, the verdict, what was shown, and the files in the folder."""
        spec = importlib.util.spec_from_file_location("live_mac", HERE / "live-mac.py")
        script = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(script)
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            results = folder / "results"
            results.mkdir()
            program(folder / script.TRIPLE / "release/examples/proof", PROOF)
            for name, line in TOOLS.items():
                program(folder / "bin" / name, f"#!/bin/sh\n{line}\n")
            script.PAUSE = 0
            script.RUNS = [
                (name, options, seconds / 10, at and at / 10, [when / 10 for when in memory])
                for name, options, seconds, at, memory in script.RUNS
            ]
            shown = io.StringIO()
            with (
                mock.patch.dict(os.environ, CASE=case, PATH=f"{folder}/bin:{os.environ['PATH']}"),
                mock.patch.object(script.platform, "system", return_value="Darwin"),
                mock.patch.object(script.platform, "machine", return_value="arm64"),
                mock.patch.object(script, "may_record", return_value=True),
                mock.patch.object(sys, "argv", ["live-mac.py", str(folder), str(results)]),
                mock.patch.object(sys, "stdin", io.StringIO(typed)),
                contextlib.redirect_stdout(shown),
            ):
                code = script.main()
            verdict = (results / "verdict.txt").read_text()
            files = {path.name: path.read_text() for path in results.iterdir()}
        print(f"\n--- {case}, typed {typed!r}: exit code {code}\n{verdict}", file=sys.stderr)
        return code, verdict, shown.getvalue(), files

    def test_a_good_set_passes(self):
        code, verdict, shown, files = self.run_case("good", "y\n")
        self.assertEqual(code, 0)
        self.assertTrue(verdict.startswith("Live pictures passed"))
        self.assertIn("Missing pictures: none.", verdict)
        self.assertIn("Footprint: 61.0 MB with the picture", verdict)
        self.assertNotIn("not measured", verdict)
        self.assertLessEqual({"still.png", "leaving.png", "build.txt", "bare.json", "moving.txt"}, set(files))
        self.assertNotIn("moving.png", files)
        self.assertIn("macOS", files["build.txt"])
        self.assertIn("cargo --config packaging/codegen.toml build", files["build.txt"])
        self.assertTrue(shown.startswith("Please connect the charger"))

    def test_a_black_window_does_not_pass(self):
        code, verdict, _, _ = self.run_case("black", "n\n")
        self.assertEqual(code, 1)
        self.assertIn("did not pass: the first window", verdict)
        self.assertIn("first window: n.", verdict)

    def test_no_answer_is_not_passed(self):
        code, verdict, _, _ = self.run_case("no answer", "")
        self.assertEqual(code, 1)
        self.assertTrue(verdict.startswith("Not decided"))
        self.assertIn("first window: none.", verdict)

    def test_missing_pictures_are_named(self):
        code, verdict, _, _ = self.run_case("no picture", "what\ny\n")
        self.assertEqual(code, 0)
        self.assertIn("Missing pictures: still.png, leaving.png.", verdict)

    def test_the_memory_is_measured_without_footprint(self):
        code, verdict, _, _ = self.run_case("no footprint", "y\n")
        self.assertEqual(code, 0)
        self.assertIn("Footprint: not measured (the command footprint gave nothing).", verdict)
        self.assertRegex(verdict, r"Resident memory: [\d.]+ MB with the picture")

    def test_a_frozen_window_does_not_pass(self):
        code, verdict, _, _ = self.run_case("frozen", "y\n")
        self.assertEqual(code, 1)
        self.assertIn("did not pass: broken: frames after the first second: 1,", verdict)

    def test_low_power_mode_decides_nothing(self):
        code, verdict, _, _ = self.run_case("low power", "y\n")
        self.assertEqual(code, 1)
        self.assertTrue(verdict.startswith("Not decided"))
        self.assertIn("Low Power Mode was on", verdict)

    def test_a_failed_build_is_kept(self):
        code, verdict, shown, files = self.run_case("failed build", "")
        self.assertEqual(code, 1)
        self.assertIn("the build failed with exit code 101", verdict)
        self.assertIn("error: no linker", files["build.txt"])
        self.assertIn("error: no linker", shown)


if __name__ == "__main__":
    unittest.main()

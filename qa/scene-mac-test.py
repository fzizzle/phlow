"""The judgement of qa/scene-mac.py with made-up results: python3 qa/scene-mac-test.py

Runs the whole script with stand-ins for the build, Phlow and what only a Mac can say.
"""
import contextlib, importlib.util, io, os, sys, tempfile, unittest, wave
from pathlib import Path
from unittest import mock

HERE = Path(__file__).parent
APP = '''#!/usr/bin/env python3
import json, os, sys, time
case, args = os.environ["CASE"], sys.argv
value = lambda flag: args[args.index(flag) + 1]
style, seconds = value("--experiments"), float(value("--seconds"))
assert "--mute" in args and value("--pose") == "scene" and os.environ["HOME"] != os.environ["REAL_HOME"]
print("phlow: first frame", file=sys.stderr)
if case == "stuck" and style == "still-water":
    time.sleep(60)
fell = case == "fell back" and style == "still-water"
if fell: print("scene: failed a made-up reason", file=sys.stderr, flush=True)
for spell in ("playing", "changes", "awake", "paused", "left"):
    if spell == "left" and case != "heavy":
        open(os.environ["HOME"] + "/gone", "w").close()
    print("scene: begin " + spell, flush=True)
    time.sleep(.12)
    moves = spell in ("playing", "changes", "awake") and style != "sleeve" and not fell
    gap = 60.0 if case == "late" and style == "painted-wall" else 20.0
    print(json.dumps(dict(spell=spell, seconds=10, pictures=625 if moves else 0, longest_ms=gap if moves else None,
        draw_ms=1.0 if moves else 0, draw_median_ms=.1, draw_p99_ms=.2 if moves else None, every_ms=16.0 if moves else None,
        quality=1, times=1, still=False, rests=spell != "awake", state="waiting" if fell else "ready" if moves else "none")), flush=True)
print("phlow: pose-ready scene %sx%s" % (value("--width"), value("--height")), flush=True)
time.sleep(60)
'''


class Judgement(unittest.TestCase):
    def run_case(self, case, typed="", pictures=True, thermal=0, footprint=True, budget=None):
        """The exit code, the verdict, what was shown, and the files in the folder."""
        spec = importlib.util.spec_from_file_location("scene_mac", HERE / "scene-mac.py")
        script = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(script)
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            results = folder / "results"
            results.mkdir()
            app = folder / script.live.TRIPLE / "release/phlow"
            app.parent.mkdir(parents=True)
            app.write_text(APP)
            app.chmod(0o755)
            script.PAUSE, script.LOOK, script.COOLING, script.POLL = 0, 0.01, 0.02, 0.02
            script.OVERHEAD, script.BUDGET, script.GRACE = 1, budget or 30, 2
            script.RUNS = [(name, style, small, 1) for name, style, small, _ in script.RUNS]
            made = script.make_library
            script.make_library = lambda root: made(root, songs=(2, 1), seconds=1, size=32)

            # What each window was started with: a Mac has no /proc to read it back from.
            started, start = {}, script.subprocess.Popen

            def popen(command, *args, **named):
                child = start(command, *args, **named)
                if "env" in named:
                    started[child.pid] = command, named["env"]["HOME"]
                return child

            def memory(pid):
                if not footprint:
                    return None, None
                command, home = started[pid]
                gone = "sleeve" in command or os.path.exists(home + "/gone")
                more = 0 if gone else 90 if case == "heavy" else 20
                return 150.0 + more, 100.0

            def output(command):
                if command[0] == "ps":
                    return "00:00:01\n" if case == "whole seconds" else "0:00.01\n"
                if command[0] == "screencapture":
                    Path(command[-1]).write_text("picture")
                return " lowpowermode 1\n" if case == "low power" and command == ["pmset", "-g"] else ""

            def tee(command, kept):
                kept.write(" ".join(command))
                return 101 if case == "failed build" else 0

            shown = io.StringIO()
            with (
                mock.patch.dict(os.environ, CASE=case, REAL_HOME=os.environ["HOME"]),
                mock.patch.object(script.platform, "system", return_value="Darwin"),
                mock.patch.object(script.platform, "machine", return_value="arm64"),
                mock.patch.object(script.live, "may_record", return_value=pictures),
                mock.patch.object(script.live, "output", output),
                mock.patch.object(script.live, "tee", tee),
                mock.patch.object(script, "screen", return_value=(1512, 982)),
                mock.patch.object(script, "thermal_state", return_value=thermal),
                mock.patch.object(script, "window_of", return_value=7),
                mock.patch.object(script, "memory", memory),
                mock.patch.object(script.subprocess, "Popen", popen),
                mock.patch.object(sys, "argv", ["scene-mac.py", str(folder), str(results)]),
                mock.patch.object(sys, "stdin", io.StringIO(typed)),
                contextlib.redirect_stdout(shown),
            ):
                code = script.main()
            verdict = (results / "verdict.txt").read_text()
            files = {path.name: path.read_bytes() for path in results.iterdir()}
        return code, verdict, shown.getvalue(), files

    def test_a_good_set_passes(self):
        code, verdict, shown, files = self.run_case("good")
        self.assertEqual(code, 0, verdict)
        self.assertTrue(verdict.startswith("The scenes passed"), verdict)
        self.assertIn("Not measured here: graphics time", verdict)
        self.assertIn("memory over the Sleeve, footprint: 20.00 of 45 MB", verdict)
        self.assertIn("window 1512x942 (asked 1512x942)", verdict)
        self.assertIn("window 320x400", verdict)
        self.assertLessEqual({"sleeve.png", "lake.png", "wall.png", "lake.err.txt", "lake.out.log", "results.json", "build.txt"}, set(files))
        self.assertNotIn("wall-smallest.png", files)
        self.assertIn(b"--build-only", files["build.txt"])
        self.assertIn(b"first frame", files["lake.err.txt"])
        self.assertIn("Run 4 of 4", shown)

    def test_a_late_wall_does_not_pass(self):
        code, verdict, _, _ = self.run_case("late")
        self.assertEqual(code, 1)
        self.assertIn("did not pass: wall: longest gap while playing", verdict)
        self.assertNotIn("lake: longest gap", verdict.splitlines()[0])

    def test_a_scene_that_fell_back_does_not_pass(self):
        code, verdict, _, _ = self.run_case("fell back")
        self.assertEqual(code, 1)
        self.assertIn("lake: the scene was shown, not the Sleeve", verdict.splitlines()[0])
        self.assertIn("scene: failed a made-up reason", verdict)

    def test_too_much_memory_does_not_pass(self):
        code, verdict, _, _ = self.run_case("heavy")
        self.assertEqual(code, 1)
        self.assertIn("lake: memory over the Sleeve", verdict.splitlines()[0])
        self.assertIn("lake: left behind after leaving", verdict.splitlines()[0])

    def test_a_missing_number_is_not_passed(self):
        code, verdict, _, _ = self.run_case("good", footprint=False)
        self.assertEqual(code, 1)
        self.assertTrue(verdict.startswith("Not decided"), verdict)
        self.assertIn("memory over the Sleeve, footprint: not measured", verdict)

    def test_processor_time_in_whole_seconds_is_no_number(self):
        code, verdict, _, _ = self.run_case("whole seconds")
        self.assertTrue(verdict.startswith("Not decided"), verdict)
        self.assertIn("processor time a second, playing: not measured", verdict)

    def test_a_stuck_run_is_stopped(self):
        code, verdict, _, _ = self.run_case("stuck")
        self.assertEqual(code, 1)
        self.assertIn("lake: the run came to its end", verdict.splitlines()[0])

    def test_the_time_with_a_window_is_capped(self):
        code, verdict, _, _ = self.run_case("stuck", budget=10)
        self.assertEqual(code, 1)
        self.assertIn("was left out", verdict)

    def test_without_pictures_the_person_is_asked(self):
        code, verdict, shown, files = self.run_case("good", "y\ny\n", pictures=False)
        self.assertEqual(code, 0, verdict)
        self.assertNotIn("lake.png", files)
        self.assertIn("lake y, wall y", verdict)
        code, verdict, _, _ = self.run_case("good", "n\ny\n", pictures=False)
        self.assertIn("did not pass: lake: the person did not see it", verdict)
        code, verdict, _, _ = self.run_case("good", "", pictures=False)
        self.assertTrue(verdict.startswith("Not decided"), verdict)

    def test_low_power_mode_decides_no_timing(self):
        code, verdict, _, _ = self.run_case("low power")
        self.assertIn("Timing decides nothing", verdict)

    def test_a_mac_that_stays_hot_is_given_up(self):
        code, verdict, shown, files = self.run_case("good", thermal=3)
        self.assertEqual(code, 1)
        self.assertTrue(verdict.startswith("Not decided"), verdict)
        self.assertIn("Given up", verdict)
        self.assertNotIn("lake.out.log", files)

    def test_a_failed_build_is_said(self):
        code, verdict, _, _ = self.run_case("failed build")
        self.assertEqual(code, 1)
        self.assertIn("the build failed with exit code 101", verdict)

    def test_the_library_is_one_a_player_can_read(self):
        spec = importlib.util.spec_from_file_location("scene_mac", HERE / "scene-mac.py")
        script = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(script)
        with tempfile.TemporaryDirectory() as folder:
            script.make_library(Path(folder) / "music", songs=(1,), seconds=1, size=16)
            with wave.open(str(Path(folder) / "music/00/01.wav")) as song:
                self.assertEqual((song.getframerate(), song.getnframes()), (44100, 44100))
            data = (Path(folder) / "music/00/01.wav").read_bytes()
            self.assertEqual(int.from_bytes(data[4:8], "little"), len(data) - 8)
            self.assertIn(b"id3 ", data)


if __name__ == "__main__":
    unittest.main()

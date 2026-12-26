"""python3 qa/test_scene.py: the limits of a listening scene catch what they are for."""
import contextlib
import io
import json
from pathlib import Path
import tempfile
import unittest

import scene

SPELLS = scene.SPELLS
MOVING = SPELLS[:3]


class Judge(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)

    def run_of(self, name, style="still-water", vram=(50, 55, 50, 50, 2), watts=48.0, gfx_ms=5, run=None, **changed):
        """A made-up run of five spells of 10 s at 62 pictures a second. `changed` is what the
        app says otherwise in a spell, and `run` what is otherwise in run.json."""
        folder = Path(self.dir.name) / name
        folder.mkdir()
        (folder / "run.json").write_text(json.dumps(dict(style=style, card="strong", hz=62.5, size="1920x1200") | (run or {})))
        out, samples, gfx, cpu = [], [], 0, 0
        for i, spell in enumerate(SPELLS):
            start = 100 + 20 * i
            moves = spell in MOVING and style != "sleeve"
            says = dict(spell=spell, seconds=10, pictures=625 if moves else 0, median_ms=16, p99_ms=17,
                        longest_ms=20 if moves else None, draw_ms=1 if moves else 0, every_ms=16 if moves else None, quality=1, times=1,
                        still=False, rests=spell != "awake", state="ready" if spell != "left" and style != "sleeve" else "none")
            out += [f"{start} scene: begin {spell}", f"{start + 10} {json.dumps(says | changed.get(spell, {}))}"]
            for n in range(51):
                samples.append(dict(s=start + n / 5, gfx=gfx, vram=300 + vram[i], gtt=30, cpu=cpu, rss=200, watts=watts))
                gfx += gfx_ms * 1_000_000 if moves else 0
                cpu += 10_000_000 if spell in MOVING else 0
        (folder / "out.log").write_text("\n".join(out))
        (folder / "samples.jsonl").write_text("\n".join(map(json.dumps, samples)))
        return folder

    def failed(self, folder, *sleeves):
        sleeves = sleeves or (self.run_of("sleeve", "sleeve", vram=(0,) * 5, watts=42.0),)
        return [row[0] for row in scene.judge([folder], sleeves) if row[4] is False]

    def test_a_run_within_the_limits_passes(self):
        good = self.run_of("good")
        self.assertEqual(self.failed(good), [])
        # Without the Sleeve nothing is compared, and nothing is claimed.
        rows = {row[0]: row for row in scene.judge([good])}
        self.assertIsNone(rows["watts over the Sleeve"][4])
        self.assertAlmostEqual(rows["graphics time a picture, Phlow in all"][1], .4, places=2)

    def test_a_gap(self):
        run = self.run_of("gap", changes=dict(longest_ms=35))
        self.assertEqual(self.failed(run), ["longest gap while songs change"])

    def test_a_picture_while_paused(self):
        self.assertEqual(self.failed(self.run_of("paused", paused=dict(pictures=1))), ["pictures while paused"])

    def test_memory_left_behind(self):
        self.assertEqual(self.failed(self.run_of("left", vram=(50, 55, 50, 50, 6))), ["left behind on the card"])

    def test_watts(self):
        self.assertEqual(self.failed(self.run_of("hot", watts=53.0)), ["watts over the Sleeve"])

    def test_another_program_on_the_card(self):
        def shared(folder, **used):
            """Each of these programs used so many ms a second."""
            rows = [json.loads(line) for line in (folder / "samples.jsonl").read_text().splitlines()]
            for row in rows[::5]:
                row["others"] = {name.replace("_", " "): 10**9 + ms * 1e6 * (row["s"] - 100) for name, ms in used.items()}
            (folder / "samples.jsonl").write_text("\n".join(map(json.dumps, rows)))
            return folder

        base = self.run_of("sleeve", "sleeve", vram=(0,) * 5, watts=42.0)
        self.assertEqual(self.failed(shared(self.run_of("alone"), sway_of_this_run=9, niri_12=4), base), [])
        self.assertEqual(self.failed(shared(self.run_of("beside"), sway_77=2), base), ["other programs on the card, a second"])
        shared(base, phlow_31=30)
        self.assertEqual(self.failed(self.run_of("later"), base), ["other programs on the card, a second"])

    def test_a_scene_that_never_came(self):
        failed = self.failed(self.run_of("failed", playing=dict(state="failed", pictures=0, longest_ms=None)))
        self.assertEqual(failed, ["the picture is there", "pictures a second", "graphics time a picture, Phlow in all",
                                  "longest gap while playing"])

    def test_a_scene_that_fails_while_songs_change(self):
        said = dict(state="failed", pictures=0, longest_ms=None)
        self.assertEqual(self.failed(self.run_of("failed", changes=said)),
                         ["the picture is there", "pictures in every other spell", "longest gap while songs change"])

    def test_steps_down_in_any_spell(self):
        for spell in MOVING:
            run = self.run_of(spell, **{spell: dict(quality=.36)})
            base = self.run_of(f"sleeve-{spell}", "sleeve", vram=(0,) * 5, watts=42.0)
            self.assertEqual(self.failed(run, base), ["steps down"])

    def test_another_card(self):
        self.assertEqual(self.failed(self.run_of("elsewhere", gfx_ms=0)), ["this card drew it"])

    def test_the_rate_that_the_view_asks_for(self):
        # One picture for three refreshes of 160 Hz, which run.json rounds to 166.7.
        run = self.run_of("third", run=dict(hz=1000 / 6), playing=dict(every_ms=18.75, pictures=533))
        self.assertEqual(self.failed(run), [])
        self.assertEqual(self.failed(self.run_of("slow", playing=dict(pictures=600)), self.dir.name + "/sleeve"),
                         ["pictures a second"])

    def test_the_playbar(self):
        self.assertEqual(self.failed(self.run_of("bar", playing=dict(rests=False))), ["the playbar had gone"])

    def said(self, *folders):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            good = scene.main(*map(str, folders))
        return good, out.getvalue()

    def test_what_it_is_compared_with(self):
        run = self.run_of("run")
        good, said = self.said(run)
        self.assertTrue(good)
        self.assertIn("not compared with the Sleeve: memory on the card", said)
        sleeve = self.run_of("sleeve", "sleeve", vram=(0,) * 5, watts=42.0)
        self.assertNotIn("not compared", self.said(run, sleeve)[1])
        for name, style, other in (("scene", "still-water", {}), ("card", "sleeve", dict(card="weak")),
                                   ("size", "sleeve", dict(size="1600x1000")), ("rate", "sleeve", dict(hz=125))):
            with self.assertRaisesRegex(SystemExit, "not a run of the Sleeve"):
                self.said(run, self.run_of(name, style, run=other))

    def test_every_folder_is_judged(self):
        runs = self.run_of("good"), self.run_of("bad", paused=dict(pictures=1))
        self.assertFalse(self.said(",".join(map(str, runs)))[0])

    def test_a_run_that_broke_off(self):
        run = self.run_of("short")
        log = run / "out.log"
        log.write_text("\n".join(log.read_text().splitlines()[:4]))
        with self.assertRaisesRegex(ValueError, "without awake, left, paused"):
            scene.judge([run])


if __name__ == "__main__":
    unittest.main()

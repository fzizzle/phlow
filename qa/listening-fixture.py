"""Generate the original Listening QA record, plus browsing context, in a new directory."""
from pathlib import Path
import subprocess
import sys

import numpy as np
from PIL import Image

root = Path(sys.argv[1])
subprocess.run([sys.executable, Path(__file__).with_name("library.py"), root, "8", "40"], check=True)
rng = np.random.default_rng(413)
rate = 44100
beat = 60 / 96
mix = np.zeros((rate * 80, 2))


def add(start, voice, pan=0):
    i = round(start * rate)
    end = min(i + len(voice), len(mix))
    mix[i:end] += voice[:end-i, None] * np.sqrt([1 - pan, 1 + pan])


def sine(turns):
    return np.sin(2 * np.pi * turns)


def keys(at, note, volume, pan, length):
    t = np.arange(int(rate * length)) / rate
    f = 440 * 2 ** ((note - 69) / 12)
    ph = t * f
    bell = sine(ph + .25 * sine(ph * 2.003) * np.exp(-5*t))
    bell += .36 * sine(ph * 1.002) + .13 * sine(ph * 3.01) * np.exp(-3*t)
    env = (1 - np.exp(-180*t)) * np.exp(-3*t/length) * np.minimum(1, (length-t)*8)
    add(at, bell * env * volume, pan)
    add(at + beat*.75, bell * env * volume*.19, -pan)


# An electric piano, a syncopated bass and brushed percussion. The second
# eight bars leave a hole in the rhythm section, then bring it back in layers.
chords = [(38, [53, 57, 60, 64]), (34, [53, 57, 60, 62]),
          (41, [52, 55, 57, 60]), (36, [50, 55, 58, 64])]
melody = [69, 72, 76, 74, 69, 65, 67, 64, 69, 72, 79, 76, 74, 70, 67, 64]
for bar in range(32):
    bass, chord = chords[bar % 4]
    at = 4 * beat * bar
    quiet = 5 <= bar % 16 < 9
    for j, note in enumerate(chord):
        keys(at + j*(.105 if quiet else .011), note, .027 if quiet else .048, -.55 + j*.32, 3.3)
    for j, off in enumerate([.5, 1.75, 2.5, 3.25]):
        if quiet and j % 2:
            continue
        keys(at + beat*off, melody[bar % 4 * 4 + j], (.035 if quiet else .079) * (.8 if j % 2 else 1), .32, 2.1)
    if quiet:
        continue
    for off in [0, 1.5, 2.75]:
        t = np.arange(int(.46*rate)) / rate
        add(at + beat*off, .44*sine(47*t + 2.4*(1-np.exp(-43*t))) * np.exp(-11*t))
        keys(at + beat*off + .046, bass - (12 if bass >= 40 else 0), .144, 0, .66)
    for off in [1, 3]:
        t = np.arange(int(.27*rate)) / rate
        snare = .09*rng.normal(size=len(t)) + .11*sine(182*t)
        add(at + beat*off + .013, snare * np.exp(-19*t), -.18)
    for i in range(8):
        t = np.arange(int(.11*rate)) / rate
        brush = np.diff(rng.normal(size=len(t)+1))
        add(at + beat*i/2 + (i % 2)*.018, brush*(.013 + .014*(i % 2))*np.exp(-45*t), .45)

for delay in [.107, .163, .253, .337]:
    n = round(delay * rate)
    mix[n:] += .095 * mix[:-n, ::-1]
mix = np.tanh(mix * 1.5)
mix[-rate*2:] *= np.linspace(1, 0, rate*2)[:, None]
album = root / "Transit"
album.mkdir()
# Two more masters for the light. The quiet one keeps the piano break.
# In the loud one the drums continue throughout. Level the stereo pair on
# a short shared window before soft limiting, preserving within-beat detail.
dense = mix.copy()
for bar in (5, 6, 7, 8, 21, 22, 23, 24):
    start = round(bar * 4 * beat * rate)
    n = round(4 * beat * rate)
    dense[start:start+n] = mix[start-4*n:start-3*n]
power = np.mean(dense**2, axis=1)
half = int(.09 * rate)
running = np.cumsum(np.pad(power, (half+1, half), mode="reflect"))
local = np.sqrt((running[2*half+1:] - running[:-2*half-1]) / (2*half+1))
dense = np.tanh(.98 * dense / np.maximum(local[:, None], .06))
dense *= 10**(-9/20) / np.sqrt(np.mean(dense**2))
assert np.max(np.abs(dense)) < 1

rest = mix.copy()
rest[4*rate:10*rate] = 0

tracks = [
    ("Departures", mix),
    ("Near Side", mix),
    ("Low Orbit", mix * .20),
    ("The Light That Arrived After We Had Already Left the City for the Last Time", mix),
    ("High Water", dense),
    ("Rest", rest),
]
for i, (title, master) in enumerate(tracks, 1):
    tags = [v for tag in [f"title={title}", "album=Transit", "artist=June Meridian",
                         "album_artist=June Meridian", f"track={i}", "date=2026"] for v in ("-metadata", tag)]
    subprocess.run(["ffmpeg", "-v", "error", "-f", "f32le", "-ar", str(rate), "-ac", "2", "-i", "-",
                    "-sample_fmt", "s16", *tags, album / f"{i}.flac"], input=master.astype("<f4").tobytes(), check=True)

# Original procedural sleeve. The granular print is baked into the fixture.
n = 1600
y, x = np.mgrid[0:n, 0:n] / n
d = np.hypot(x-.78, y-1.39) - .985
stops = [-1, -.28, -.08, -.02, -.005, .002, .025, .09, .27, .7]
inks = ["07121b", "0e2632", "451e25", "b13924", "f8904a", "fff1ba", "ffb86b", "ea6136", "76354a", "112d43"]
rgb = np.array([list(bytes.fromhex(c)) for c in inks])
paper = np.stack([np.interp(d, stops, c) for c in rgb.T], axis=-1)
moon = np.hypot(x-.66, y-.265)
paper[moon < .068] = [255, 233, 183]
paper += rng.normal(0, 4.5, (n, n, 1))
Image.fromarray(paper.clip(0, 255).astype("uint8")).save(album / "cover.jpg", quality=96)

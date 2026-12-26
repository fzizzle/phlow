"""qa/library.py DIR ALBUMS SONGS [--sound]: a made-up library for the gates.

ALBUMS records with a cover each and SONGS songs in all, silent MP3s of a few
seconds by a fifth as many artists. No two covers are the same up to 1,000
records; after that they come again. With --sound there is one more record, "Gate
Songs", six minutes of noise: MP3s, FLACs cut from one take that have to join
without a gap, and FLACs at other rates, which need another stream.

Needs ffmpeg and Pillow. Writes nothing outside DIR, which must not exist.
"""

import colorsys
import io
import os
import random
import struct
import subprocess
import sys
from pathlib import Path


FIRST = "Amber Birch Calla Delta Ember Fable Gale Hazel Iris Juniper Kite Linden Marlow Nettle Opal Paper Quiet River Sable Tidal Umber Velvet Willow Yarrow Zephyr".split()
SECOND = "Arcade Bells Choir Drive Estate Foxes Garden Hotel Island Kites Lanterns Motel Orchestra Parade Quartet Radio Sisters Trio Union Weather".split()
WORDS = "After Again Blue Bright City Cold Dance Deep Drift Fall First Glass Gone Heart Hour Last Light Long Moon Night Ocean Over Rain Red Road Salt Shade Sky Slow Snow Star Still Stone Sun Tide Under Water Wild Wind Year".split()
R = random.Random(26)


def ffmpeg(*args):
    subprocess.run(["ffmpeg", "-v", "error", "-y", *map(str, args)], check=True)


def cover(n):
    # Here, so that a Mac without Pillow can use the tags.
    from PIL import Image, ImageDraw

    rng = random.Random(n)
    color = lambda: tuple(int(255 * v) for v in colorsys.hsv_to_rgb(rng.random(), rng.uniform(0.3, 0.9), rng.uniform(0.2, 1)))
    im = Image.new("RGB", (640, 640), color())
    d = ImageDraw.Draw(im)
    for _ in range(8):
        x, y, r = rng.randint(0, 640), rng.randint(0, 640), rng.randint(40, 260)
        (d.ellipse if rng.random() < 0.6 else d.rectangle)((x - r, y - r, x + r, y + r), fill=color())
    out = io.BytesIO()
    im.save(out, "JPEG", quality=85)
    return out.getvalue()


def frame(name, text):
    body = b"\x03" + text.encode()
    return name + struct.pack(">I", len(body)) + b"\0\0" + body


def tag(title, album, artist, year, track):
    """An ID3v2.3 tag. Written by hand: 100,000 of them take seconds."""
    frames = b"".join(
        frame(k, v)
        for k, v in [(b"TIT2", title), (b"TALB", album), (b"TPE1", artist), (b"TPE2", artist), (b"TYER", str(year)), (b"TRCK", str(track))]
    )
    size = len(frames)
    return b"ID3\x03\0\0" + bytes((size >> s) & 0x7F for s in (21, 14, 7, 0)) + frames


def main():
    args = [a for a in sys.argv[1:] if a != "--sound"]
    out, albums, songs = Path(args[0]), int(args[1]), int(args[2])
    out.mkdir(parents=True)
    work = out.parent / (out.name + ".work")
    work.mkdir()
    ffmpeg("-f", "lavfi", "-i", "anullsrc=r=44100:cl=mono", "-t", "4", "-b:a", "32k", "-map_metadata", "-1", "-id3v2_version", "0", work / "s.mp3")
    silence = (work / "s.mp3").read_bytes()
    names = [f"{a} {b}" for a in FIRST for b in SECOND]
    R.shuffle(names)
    artists = max(1, min(len(names), albums // 5))
    covers = {}
    for n in range(albums):
        artist = names[n % artists]
        album = " ".join(R.sample(WORDS, R.randint(1, 3))) + f" {n}"
        folder = out / f"{n % artists:03}" / f"{n:05}"
        folder.mkdir(parents=True)
        key = n % 1000
        if key not in covers:
            covers[key] = folder / "cover.jpg"
            covers[key].write_bytes(cover(key))
        else:
            os.link(covers[key], folder / "cover.jpg")
        year = R.randint(1962, 2026)
        for t in range(songs * n // albums, songs * (n + 1) // albums):
            track = t - songs * n // albums + 1
            (folder / f"{track:02}.mp3").write_bytes(tag(" ".join(R.sample(WORDS, 3)), album, artist, year, track) + silence)
    if "--sound" in sys.argv:
        sound(out, work)
    for f in work.iterdir():
        f.unlink()
    work.rmdir()
    print(f"{out}: {albums} records, {songs} songs")


def sound(out, work):
    folder = out / "gate"
    folder.mkdir()
    (folder / "cover.jpg").write_bytes(cover(-1))
    noise = lambda rate, seconds, to, *more: ffmpeg("-f", "lavfi", "-i", f"anoisesrc=c=pink:r={rate}:a=0.2:seed=26", "-t", seconds, "-ac", "2", *more, to)
    tags = lambda t, title: [x for kv in (f"title={title}", "album=Gate Songs", "artist=The Gates", "album_artist=The Gates", f"track={t}") for x in ("-metadata", kv)]
    noise(44100, 400, work / "take.wav")
    t, at = 0, 0

    def cut(seconds, kind, title):
        nonlocal t, at
        t += 1
        to = folder / f"{t:02} {title}.{'mp3' if kind == 'mp3' else 'flac'}"
        codec = ["-c:a", "libmp3lame", "-b:a", "320k"] if kind == "mp3" else ["-c:a", "flac"]
        ffmpeg("-ss", at, "-t", seconds, "-i", work / "take.wav", *codec, *tags(t, title), to)
        at += seconds

    cut(8, "mp3", "opening")
    cut(62, "mp3", "long")
    for n in range(6):
        cut(15, "flac", f"joined {n}a")
        cut(15, "flac", f"joined {n}b")
        cut(15, "mp3", f"mp3 {n}")
        if n in (1, 3):
            t += 1
            noise((48000, 96000)[n // 2], 15, folder / f"{t:02} other rate {n}.flac", "-c:a", "flac", "-sample_fmt", "s32", *tags(t, f"other rate {n}"))


if __name__ == "__main__":
    main()

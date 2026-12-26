#!/usr/bin/env python3
"""qa/tour.py FOLDER WIDTH OUT

Puts the pictures of a tour (see qa/shoot.sh) on one sheet: of each stop the
part of the window around it, with its number and name. FOLDER has the pictures
01.png, 02.png ... and `stops`, the lines the app printed; WIDTH is that of the
window in logical pixels.
"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

AROUND = (110, 60)  # logical pixels kept around a stop, across and down: its hint is beside it
COLUMNS, CELL, GAP, LABEL = 4, (460, 240), 14, 26

folder, width, out = Path(sys.argv[1]), float(sys.argv[2]), sys.argv[3]
stops = [line.split() for line in (folder / "stops").read_text().splitlines()]
rows = -(-len(stops) // COLUMNS)
sheet = Image.new("RGB", (GAP + COLUMNS * (CELL[0] + GAP), GAP + rows * (CELL[1] + LABEL + GAP)), "#15181c")
draw, font = ImageDraw.Draw(sheet), ImageFont.load_default(15)
for i, stop in enumerate(stops):
    n, name, (x, y, w, h) = int(stop[2]), stop[3], map(float, stop[4:8])
    shot = folder / f"{n:02}.png"
    left, top = GAP + i % COLUMNS * (CELL[0] + GAP), GAP + i // COLUMNS * (CELL[1] + LABEL + GAP)
    draw.text((left, top), f"{n}  {name}", fill="#d6dde3", font=font)
    if not shot.exists():
        draw.text((left, top + LABEL), "no picture: the next stop came first", fill="#ff8080", font=font)
        continue
    picture = Image.open(shot).convert("RGB")
    scale = picture.width / width
    if h == 0:
        x, y, w, h = 0, 0, width, picture.height / scale
    box = [round(v * scale) for v in (x - AROUND[0], y - AROUND[1], x + w + AROUND[0], y + h + AROUND[1])]
    box = [max(box[0], 0), max(box[1], 0), min(box[2], picture.width), min(box[3], picture.height)]
    part = picture.crop(box)
    part.thumbnail(CELL)
    sheet.paste(part, (left, top + LABEL))
sheet.save(out)
print(f"tour: {out}, {len(stops)} stops")

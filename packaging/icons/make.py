#!/usr/bin/env python3
"""Makes the app icon for 16, 24, 32 and 48 px from assets/logo.

Up to 32 px it is one of the marks that were drawn for a size, pixel for pixel
and in the app icon's colours, on the app icon's tile: the 16 px mark fills the
smallest icon, and the 16 and 24 px marks keep a margin in the next two. At
48 px it is the app icon itself. The larger ones are in assets/logo/png.

Needs rsvg-convert. The results are kept in git: run it only when the logo
changes.
"""

import re
import subprocess
from pathlib import Path

here = Path(__file__).parent
logo = here.parent.parent / "assets/logo"
app_icon = (logo / "phlow-app-icon.svg").read_text()
tile, wave, water = re.findall(r'<path fill="(#\w+)"', app_icon)
tile_path = re.search(r'<path fill="#\w+"[^>]*/>', app_icon).group(0)


def png(svg, size):
    out = here / f"phlow-{size}.png"
    subprocess.run(["rsvg-convert", "-w", str(size), "-h", str(size), "-o", out], input=svg.encode(), check=True)


for size, drawn_for in [(16, 16), (24, 16), (32, 24)]:
    upper, lower = re.findall(r'<path (d="[^"]*")/>', (logo / f"phlow-mark-{drawn_for}.svg").read_text())
    margin = (size - drawn_for) // 2
    png(
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {size}">'
        f'<g transform="scale({size / 128})">{tile_path}</g>'
        f'<g transform="translate({margin} {margin})">'
        f'<path fill="{wave}" {upper}/><path fill="{water}" {lower}/></g></svg>',
        size,
    )
png(app_icon, 48)

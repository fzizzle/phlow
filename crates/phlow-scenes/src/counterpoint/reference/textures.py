"""Makes silk.bin and grain.bin from the picture in the approved page.

    python3 textures.py PRINT_DIR

Red, averaged 4x4, is the cloud on the wall; blue is the grain. One byte a point, by rows.
"""
import base64
import io
import pathlib
import sys

import numpy
from PIL import Image

text = (pathlib.Path(sys.argv[1]) / "texture.js").read_text()
data = text.split("base64,", 1)[1].split("'", 1)[0]
points = numpy.asarray(Image.open(io.BytesIO(base64.b64decode(data))).convert("RGB")).astype(float)
assert points.shape == (512, 512, 3), points.shape
out = pathlib.Path(__file__).parent.parent
silk = points[..., 0].reshape(128, 4, 128, 4).mean(axis=(1, 3))
(out / "silk.bin").write_bytes(silk.round().astype("uint8").tobytes())
(out / "grain.bin").write_bytes(points[..., 2].astype("uint8").tobytes())

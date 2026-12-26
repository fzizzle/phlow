"""Writes golden.bin beside itself: what the measured rows of the test sound have to be.
Needs numpy and nothing else: python3 crates/phlow-audio/tests/rows/golden.py

The formulas are those the listening scenes were designed with, for 48 kHz only. The test
sound is made here and once more in ../rows.rs. golden.bin holds 20 sums (u32, little endian)
that show whether both made the same sound, then ten rows of 1200 bytes in the order of ROWS."""
from pathlib import Path
import numpy as np

RATE, SR, SIZE = 60, 48000, 4096
SECONDS = 20
BANDS = dict(sub=(20, 60), bass=(60, 160), lowmid=(160, 500), mid=(500, 2000), presence=(2000, 6000), air=(6000, 16000))
ROWS = ['loudness', *BANDS, 'onset', 'brightness', 'width']


def noise(state, n):
    """The states of a small random generator, one a sample."""
    out = np.empty(n, np.int64)
    for i in range(n):
        state = (state * 1664525 + 1013904223) & 0xffffffff
        out[i] = state
    return out


def sound(rate):
    """The test sound as 16-bit samples, two columns: silence, a beat, four tones, hits that
    lie wide, in the middle and out of phase, a tone that rises, and one click near the end."""
    n = SECONDS * rate + 123
    t = np.arange(n) / rate
    left, right = noise(1, n), noise(77777, n)
    l, r = np.zeros(n), np.zeros(n)

    at = (t >= 2) & (t < 6)
    u = (t[at] - 2) % .5
    l[at] = r[at] = .8 * np.exp(-12 * u) * (.6 * np.sin(2 * np.pi * 50 * u) + .4 * np.sin(2 * np.pi * 110 * u))

    at = (t >= 6) & (t < 10)
    second = np.floor(t[at])
    f = np.array([300, 1000, 4000, 9000])[second.astype(int) - 6]
    l[at] = r[at] = .25 * np.sin(2 * np.pi * f * (t[at] - second))

    at = (t >= 10) & (t < 14)
    j = np.floor((t[at] - 10) / .37)
    u = t[at] - 10 - .37 * j
    l[at] = .3 * np.exp(-30 * u) * ((left[at] >> 16) / 32768 - 1)
    r[at] = l[at] * np.array([1, 0, -1])[j.astype(int) % 3]

    at = (t >= 14) & (t < 18)
    u = t[at] - 14
    p = 2 * np.pi * 100 * 4 / np.log(120) * (120 ** (u / 4) - 1)
    l[at] = r[at] = .9 * 10 ** ((-50 + 12.5 * u) / 20) * np.sin(p)

    click = (rate * 2399 + 60) // 120
    l[click] = r[click] = .9

    # A floor of about -60 dB, or empty bins would compare rounding errors.
    floor = (t >= 2)[:, None] * ((np.stack([left, right], 1) >> 16) % 65 - 32)
    return np.round(np.stack([l, r], 1) * 32000).astype(np.int64) + floor


def spectrum(mono, hop, frames):
    """The length of each bin, bins by frames. Frame i is centred on sample hop * i."""
    window = .5 - .5 * np.cos(2 * np.pi * np.arange(SIZE) / SIZE)
    padded = np.pad(mono, SIZE // 2)
    out = np.empty((SIZE // 2 + 1, frames))
    for i in range(frames):
        out[:, i] = np.abs(np.fft.rfft(padded[i * hop:i * hop + SIZE] * window))
    return out


def smooth(flux):
    k = np.arange(-96, 97)
    kernel = np.exp(-k * k / 1152)
    return np.convolve(np.pad(flux, 96, 'symmetric'), kernel / kernel.sum(), 'valid')


def measure(y, rate):
    """The ten rows of a song at 48 kHz, as bytes."""
    assert rate == SR
    n = len(y); hop = SR // RATE; frames = n // hop
    mono, side = y.mean(1), (y[:, 0] - y[:, 1]) / 2
    S = spectrum(mono, hop, frames)
    freq = np.fft.rfftfreq(SIZE, 1 / SR)
    data = {}
    for key, (lo, hi) in BANDS.items():
        e = np.sqrt((S[(freq >= lo) & (freq < hi)] ** 2).sum(0))
        data[key] = np.clip(e / (np.percentile(e, 99.5) + 1e-9), 0, 1)
    m = mono[:frames * hop].reshape(frames, hop); s = side[:frames * hop].reshape(frames, hop)
    rms = np.sqrt((m ** 2).mean(1) + 1e-12)
    data['loudness'] = np.clip((20 * np.log10(rms) + 60) / 60, 0, 1)
    flux = np.maximum(0, np.diff(np.log1p(60 * S), axis=1, prepend=S[:, :1] * 0)).sum(0)
    flux[0] = 0
    flux = np.maximum(0, flux - smooth(flux))
    data['onset'] = np.clip(flux / (np.percentile(flux, 99.5) + 1e-9), 0, 1)
    cen = (S * freq[:, None]).sum(0) / (S.sum(0) + 1e-9)
    data['brightness'] = np.clip(np.log2(np.maximum(cen, 60) / 60) / np.log2(12000 / 60), 0, 1)
    data['width'] = np.clip(np.sqrt((s ** 2).mean(1) + 1e-12) / (rms + 1e-6), 0, 1)
    return {k: np.clip(np.round(np.nan_to_num(v) * 255), 0, 255).astype(np.uint8) for k, v in data.items()}


def main():
    y = sound(SR)
    sums = np.abs(y[:SECONDS * SR]).reshape(SECONDS, -1).sum(1).astype('<u4')
    rows = measure(y / 32768, SR)
    out = sums.tobytes() + b''.join(rows[k].tobytes() for k in ROWS)
    Path(__file__).with_name('golden.bin').write_bytes(out)
    print(len(out), 'bytes; first 100 frames: width', set(rows['width'][:100].tolist()),
          'loudness', set(rows['loudness'][:100].tolist()), '; widest', rows['width'].max())


if __name__ == '__main__':
    main()

# Performance on a Mac

Measured on a MacBook Pro (M5) with made-up music. The cost of the listening scenes there is in [Live pictures](../live-pictures.md#on-a-mac).

## Memory, 26 December 2026

Before and after the leaner cover cache, in windows of 892x1121 points at 2x, muted, on the same MacBook on its charger while it was in use. Footprint in MB, 300 made-up albums with 3,222 songs, the scenes with a small library of large covers. Where there were several runs, all are given.

| | Before | After |
|---|---|---|
| Standing still after a fling through the covers | 315, 316, 309 | 149, 148, 143 |
| Painted Wall, playing | 308, 307 | 259, 259 |
| Painted Wall while songs change | 358, 352 | 327, 323 |
| Painted Wall with the playbar | 353, 350 | 272, 270 |
| Still Water, playing / while songs change | 271 / 296 | 253 / 262 |

- The covers meet the aim, which was half. The two scenes do not: most of what they hold is the picture itself and what GPUI and the card's driver need for it.
- No cover came late in any run. Frames within 12.5 ms: 99.25 to 99.5% before, 99.25 to 100% after. The plan asked for 99.9%, which neither build kept up while the Mac was in use.
- At the end of the fling the two builds show the same picture, to 1 of 255 in any colour.
- The covers near the front are kept, 24 MiB in place of 128, and unused textures up to 8 MiB in place of 32. Blocks of 128 KiB and more come from the system and go back to it when they are freed (`phlow-app/src/heap.rs`), which costs an import about 5% more instructions. Painted Wall keeps one sheet while a song plays, unless the ghost of the song before is on the other.
- Scrolling does not wait for the screen: `nextDrawable` had 19 of the 2,231 samples of the main thread during a fling.
- On battery the scenes draw 30 pictures a second. Tests cover it, but nobody has pulled the plug during a run yet.

## Graphics work of the scenes, 26 December 2026

Before and after solid images were drawn without blending, in windows of 892x1121 points at 2x, muted, at 60 pictures a second on the same MacBook on its charger. Milliseconds of graphics time a second for Phlow alone, medians of 5 s, runs in turn, with the chip at its lowest clock (338 of 1620 MHz). Watts are the whole chip's graphics.

| | Before | After |
|---|---|---|
| Still Water | 174.2, 174.7 (0.29, 0.28 W) | 154.1, 154.9 (0.25, 0.25 W) |
| Painted Wall | 151.6, 151.9 (0.24, 0.24 W) | 130.7, 131.7 (0.21 W, read once) |

- GPUI's pass blended the scene and the cover over what they hide. Images known to be solid are now drawn without blending, so the card leaves out what is beneath. Tests find no pixel changed.
- The compositor takes about as much for an empty window of this size that is redrawn 60 times a second. Only fewer pictures would lower that.
- Tried, and left out: colours of 16 bits in the water (5 of 92 without a window, but a lake that has settled came back up to 2 of 255 apart where the test allows 1; with the tone in 32 bits it passed and saved nothing), the same for the light of Painted Wall (3 of 98), leaving out sums whose weight is 0 in the water (nothing), a stored slope for Painted Wall (nothing), and a layer of its own for the scene (about 15 net, estimated: the compositor pays for the second layer).

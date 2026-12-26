# Live pictures

A live picture is an ordinary GPUI image whose pixels our own shader passes draw on the graphics card. The two listening scenes, Still Water and Painted Wall, are made of them. GPUI itself is the published 0.3.0.

They work on Linux on both graphics cards, and on a MacBook Pro (M5, 120 Hz). Two limits are missed. On the RX 9070 XT a picture every 16 ms counts as .18 ms of graphics time in place of .10, which is accepted for now, for the reasons below. And single frames hold the window's thread for longer than .3 ms. Still Water and Painted Wall ran in windows there on 25 December and are offered on a Mac too, see [below](#on-a-mac).

## How it works

1. The app makes a `phlow_live::Live` with a function that builds the picture, and paints a 1x1 `RenderImage` that has its `image_id()`. It passes `paint_image` the same rectangle twice, since GPUI would cut the one pixel into pieces, and clips with the content mask only.
2. These ids lie above any that GPUI gives out. The renderer's atlas answers one with a made-up tile, so nothing is uploaded, nothing can evict it, and the sprite is always alone in its batch.
3. Before its own pass the renderer tells its `phlow_live::Slots` which pictures the frame shows and how large. `Slots` runs their passes into textures of their own and submits them.
4. The stock sprite pipeline draws that texture where the image was painted. Order, opacity, corners and masks work as for any image.

`Slots` decides everything else:

- A picture is built on a thread of its own, visible or not, and only one at a time in the whole app. One that is no longer wanted when its turn comes is not built. `changed` is called at the end of every build; the app then asks for the frame that shows it, also if the state is the same as before.
- Each window gets a `Live` of its own. The state is that of one window.
- A new size gives a new target. A picture that answers "nothing new" costs no submit.
- Errors of the card, errors of the picture and panics end in `State::Failed` for this picture alone. It is not tried again on the same device. After a lost device the renderer starts with new `Slots`, which build it anew from the app's state, so keep painting a picture that has failed.
- A picture that a frame no longer shows is freed in that frame, and its state goes from `Ready` back to `Waiting` without a call of `changed`, so that the app paints its ground when it shows the picture again. The renderer then polls the card on another thread, so the memory comes back without a further frame.

Make shader modules with `phlow_live::shader`. A module made by the device itself fails as well, but wgpu keeps the compiler's text out of that error.

`draw` runs on the window's thread while GPUI holds the app. It reads shared inputs and never calls GPUI.

Paint nothing full-size beneath a picture that is `Ready` and opaque: the card would fill those pixels twice.

## On a Mac

GPUI draws with Metal there. The first live picture has wgpu wrap GPUI's own Metal device and command queue, on another thread, and `phlow_live::wake` then has the app ask for a frame. `Slots` and the pictures are the same code as on Linux. Work that wgpu commits to that queue before GPUI commits its frame runs first; the run below showed it, and Metal's own checks had no complaint. If the wrapping fails, the log says `live: failed` once, and the picture stays `Waiting`, so what the app shows in its place stays too.

`qa/macos.sh --pack` makes the package on Linux. On the Mac, `qa/macos.sh --live` builds the proof, opens five windows and asks one question about what the first one showed. It then says whether it passed, and names the folder with the results, `qa/out/live-mac`. `qa/live-mac-test.py` checks its judgement with made-up results on any computer.

`qa/macos.sh --scenes` runs the scenes in windows ([what it does](../qa/README.md#the-listening-scenes-on-a-mac)). On 25 December 2026 it ran on the same MacBook, on the charger, at 60 pictures a second, filling the screen (3600x2260 pixels). Its verdict was "did not pass", since it holds a Mac against the limits for Linux:

| | Still Water | Painted Wall | Linux limit |
|---|---|---|---|
| Pictures a second, playing | 60.0 | 59.9 | 58.8 |
| Longest gap, playing / songs change | 16.9 / 25.5 ms | 17.0 / 29.5 ms | 34 ms |
| Draw on the window's thread, median / 99% | .12 / .18 ms | .10 / .17 ms | .30 ms |
| Processor a second, playing / with the playbar | 116 / 147 ms | 115 / 135 ms | 100 ms |
| Memory over the Sleeve | 73 MB | 117 MB | 45 and 65 MB |
| Left behind after leaving | 6.1 MB | -1.5 MB | 5 MB |

Both are offered there all the same, since they ran smoothly. While songs changed the wall came to 54 pictures a second.

That was before the leaner memory of 26 December 2026, [measured in a smaller window](mac/performance.md#memory-26-december-2026). On battery the scenes draw 30 pictures a second since then.

One run of `qa/macos.sh --live` on 24 December 2026: MacBook Pro (Mac17,2, M5), macOS 27.3, its own 120 Hz screen, on the charger, not hot. It passed.

| Run | Measured on the Mac |
|---|---|
| A picture every 8.33 ms, 9 s | 99% within .05 ms, longest 8.40, drift -.04 |
| Ready after the first paint | 162 ms the first time, 48 to 105 ms afterwards |
| The window's thread while building | at most .37 ms |
| The window's thread a frame after | median .27 ms, 99% within .48, longest .59; the limit is .3 |
| Standing still | 0 frames after the first second |
| A shader that does not compile | the window goes on at 120 Hz, one line in the log |
| Footprint, picture against `--bare` | 170 MB against 127; 4 s after it went 82 against 84 |

The window was 892x1121 points, as the system had put it beside another, so 1100x700 was not tried. Not tried either: Low Power Mode (GPUI calls the power mode "Unknown" there, so the script cannot see it), a second screen, waking from sleep, a build with `packaging/codegen.toml`. One frame of 16.7 ms and one of 21.7 ms came in runs in which pictures of the screen were being taken; whether that was the cause was not tested.

## How the window is redrawn

The window is `Paced`: the app, cached, and beside it an empty view. A picture reads its own clock, so a frame that only brings one tells the empty view, and GPUI replays what the app painted last. The app is rendered again whenever something of its own has changed, as before: input, the player, a fade, a flight, words that come or go, a new step of the pace, or a clock that the scene has to be told of. The playbar keeps its own timer, so it goes on by its beats, as beside the Sleeve. While a screen reader listens the app is rendered for every picture, since a replay would tell it nothing. A view without a scene draws as it did.

Measured on 25 December 2026 on the RX 9070 XT at 3840x2160, a picture every 12 ms, processor time of all threads a second, medians of three runs of 10 s in turn, on a computer in use:

| | Playbar gone, before and after | Playbar there, before and after |
|---|---|---|
| Painted Wall | 41, 29 ms | 48, 34 ms |
| Still Water | 33 to 38, 29 ms | 49 to 53, 39 ms |

The goal of the leaner round was 20 ms with the playbar gone and 40 with it there. The joined round gave the wall one bad run with the playbar there (48, 54). Two later pairs in quieter turns gave 54, 41 and 45, 32 with it there and 43, 46 and 31, 26 with it gone: lighter with the playbar, by about a quarter, and hardly changed without it. The figure still moves with whatever else the computer does.

## Updating the copies of the renderers

The READMEs of [the Linux copy](../vendor/gpui_renderer_wgpu/README.md) and [the Mac copy](../vendor/gpui_platform_apple/README.md) list every change and how to check it. After an update also run `cargo test -p phlow-live` and `qa/live.sh`.

## What it costs

`qa/live.sh CARD WxH@HZ SECONDS [options]` runs `crates/phlow-live/examples/proof.rs` on a headless screen of its own on either card. Three runs of 12 s each, in turn with the same window without a picture (`--bare`), release build. "A picture every 16 ms" is `--pace 2` on the first card, and `--pace 1` at 60 Hz on the second:

| Run | Limit | Measured | |
|---|---|---|---|
| RX 9070 XT, 3840x2160, a picture every 16 ms, less `--bare` | .10 ms a frame | **.18 ms** (.65 less .47, both at about 730 MHz) | missed |
| Radeon 610M, 1920x1200, a picture every 16 ms, less `--bare` | .80 ms a frame | .42 ms (.90 less .49, at about 780 MHz) | met |
| RX 9070 XT, 3840x2160, `--pace 1` at 8 ms, less `--bare` | none | .12 ms (.22 less .10, at about 1,500 MHz) | |
| Radeon 610M, 1920x1200, `--pace 1` at 8 ms, less `--bare` | none | .41 ms (.90 less .49, at about 1,030 MHz) | |
| RX 9070 XT, pace against 16 ms | 99% within .5 ms, none over 32, drift under 1 ms | 99% within .30 ms, longest 17.0, drift at most .58 | met |
| `--still` after the first second | 0 frames, 0 ms | 0 frames, 0 ms on both | met |
| The window's thread while building | 4 ms | .13 ms; ready 10 to 12 ms after the first paint | met |
| The window's thread a frame after | .3 ms | 99% within .17 ms; single frames up to 1.0 (strong) and 1.4 (weak) | missed by single frames |
| `--leave 5`, 2 s later, against `--bare` | 5 MB | strong 1.2 MB on the card, .4 in the process; weak 0 and .4 | met |
| the same with `--hold` | 5 MB | strong 1.4 and .8; weak 0 and none | met |
| `--fail` | draws on, one line, exit code 0 | so on both | met |
| 400x400 to 1600x1000 and back, twice | no error, memory as before | no error; 4 MB more on the card, the same as with `--bare` | met |

"The process" is its private memory (`RssAnon`).

**What the counter measures.** The driver adds up the time from when each job is scheduled to when it is finished (`drm-engine-gfx`). That includes waking the card, and a frame with a picture has two jobs whose times can overlap. So the same window without a picture counts as .47 ms a frame every 16 ms and as .10 every 8 ms. Compare only runs of the same pace. It stays the yardstick for the scenes, since their browser versions were measured with it.

**About the missed limit.** The row at 16 ms stays missed, and at 8 ms it is .12. By the card's own clock (timestamps around GPUI's pass, `what_showing_it_costs` in `wgpu_live.rs`), showing a picture in place of a plain ground costs that pass this much more:

| | One frame after another | A frame every 16 ms |
|---|---|---|
| RX 9070 XT, 3840x2160 | .03 ms (.061 less .035) | .05 ms (.105 less .053) |
| Radeon 610M, 1920x1200 | .10 ms (.246 less .145) | .16 ms (.662 less .504) |

The picture's own pass is not in these numbers. A picture that draws its last pass straight into GPUI's pass could save at most about this. It would lose the cap on pixels, the free frames when nothing is new and the isolation of errors, and on a Mac it would need Metal shaders of our own. So it is not built.

**About the pace.** One round while the computer was busy had 99% within .47 to .75 ms and one gap of 23.9 ms. The window without a picture was up to .58 ms off in that round. Headless screens only know whole milliseconds, so true 160 Hz is not proven; that takes a run on a real screen.

**Card memory in small blocks.** The renderer asks wgpu for blocks of 4 MiB. Without that, `--leave 5` kept 33 MB more than `--bare`. For the ordinary app, with 40 made-up albums, it takes the memory on the card from 267 to 235 MB at 4K on the RX 9070 XT and from 114 to 92 MB on the Radeon 610M. The first frame comes after 109 ms as before, and after 105 ms in place of 110 on the weak card (medians of four).

# Checks

Run everything from the top of the repository. Nothing here makes a
sound, and nothing touches `~/Music`, the real config, the clipboard or the audio devices.

Once: `export GRIM=/path/to/grim` if it is not on the PATH, and `cargo build --release -p phlow-app` after each change.

| Check | Command |
|---|---|
| Tests | `cargo test --workspace` |
| PipeWire tests, in a private graph | `cargo test -p phlow-audio --features pipewire` |
| Lints | `cargo clippy --workspace --all-targets` |
| A finished program for a Mac, built on GitHub | `gh workflow run tests.yml -f where=mac-app`, then `gh run download RUN` with the number of that run |
| Licences | `cargo install cargo-deny --locked --root target/tools`, then `target/tools/bin/cargo-deny check licenses` |
| Installer | `packaging/test.sh` |
| A picture of a state | `qa/shoot.sh POSE W H [NAME]`; its head lists the poses |
| Pictures on a Mac, without a window or sound | `qa/mac-stills.sh OUT [NAME...]`; made-up library, 2x |
| Every keyboard stop of a view | `qa/shoot.sh tour:POSE W H` |
| Processor use, paused and playing | `PHLOW_QA_THREADS=1 PHLOW_QA_SECONDS=10 qa/shoot.sh playing 840 1400`, and `paused` |
| From a key to the result in search | `qa/shoot.sh type-search 840 1400` |
| Media keys, sleep lock, remembered place | `PHLOW_QA_LIBRARY=DIR qa/desk.sh 840 1400` |
| The installed program | the same with `PHLOW_BIN=PREFIX/bin/phlow` |
| Start-up times | the same with `PHLOW_QA_STARTS=5` |
| Libraries for the gates | `python3 qa/library.py DIR 500 3100 --sound`, and `python3 qa/library.py DIR 8000 100000` |
| Even frames | `PHLOW_QA_LIBRARY=DIR qa/gate.sh pace fling 840x1400`; also `half`, `full` and the other poses |
| The same beside a window, or after being scrolled away | with `PHLOW_QA_BESIDE=1`, or `PHLOW_QA_AWAY=1` |
| What a listening view costs, against its limits | `python3 qa/listening-fixture.py DIR`, then `qa/live.sh weak 1920x1200@60 10 scene still-water DIR`; its head says how to compare it with the Sleeve |
| A picture of our own shaders by itself | build `proof` as the head of `qa/live.sh` says, then `qa/live.sh strong 3840x2160@125 12 --pace 2` |
| Those limits | `python3 qa/test_scene.py` |
| Sound during flings and scans | `PHLOW_QA_LIBRARY=DIR qa/gate.sh sound 300` |
| Changes of width, then long motion | `PHLOW_QA_LIBRARY=DIR qa/gate.sh resize 1000 600` |
| A changed theme file | `PHLOW_QA_LIBRARY=DIR qa/gate.sh theme` |
| Memory after 100 records | `PHLOW_QA_LIBRARY=DIR qa/gate.sh memory 840x1400` |

`qa/gate.sh` takes the screen: it shows the last, empty workspace and goes back at the end. While it runs, nothing
else should: no build, no other Phlow. `TMPDIR` has to be short, because a PipeWire socket's path may have 107 letters.

## What a listening scene costs

`qa/listening-fixture.py DIR` makes the music: one record with a song written for this, whose rhythm stops and comes back, and other records with covers of their own. `qa/live.sh CARD WxH@HZ SECONDS scene STYLE DIR` runs the release app with `--pose scene` on a headless screen of its own, on the graphics card that is named, with a silent sound graph. The pose goes through five spells, each as long as `SECONDS`, but `changes` always lasts 15 s:

| Spell | What happens |
|---|---|
| `playing` | A song plays, and nobody is there: the playbar has gone |
| `changes` | Ten times the next song |
| `awake` | Somebody is there all the time, so the playbar stays |
| `paused` | From 5 s after pausing |
| `left` | From 3 s after leaving the view |

`qa/scene.py` reads the driver's counters and the process five times a second, and holds each spell against the limits. It refuses a run in which another program used the same card for more than 1 ms a second, since the power is the whole card's, and prints the card's clocks and who used it. For memory and power it needs a run of the Sleeve in the same size: `OUT=A qa/live.sh ... scene sleeve DIR`, then `SLEEVE=A qa/live.sh ... scene still-water DIR`. A timing counts only on a quiet computer.

## Mac playback

After building the Apple Silicon release with `qa/macos.sh --build-only`, double-click [Phlow Music.command](../packaging/Phlow%20Music.command) in Finder and choose a music folder. Press Play to open the default output. This launcher keeps settings and the library index in `~/Library/Application Support/Phlow Preview`. It respects `PHLOW_MUTE`.

The player and search previews each use a Core Audio output unit. The first implementation accepts mono and stereo. To test the actual render callback in memory on a Mac, run the following command.

```sh
cargo test --locked --release --target aarch64-apple-darwin -p phlow-audio --lib coreaudio_sink
```

The tests use Apple's GenericOutput unit with synthetic samples. They never start the hardware. Muted launches, poses and benchmarks use the silent sink. They cannot establish whether the default output sounds correct.

## The listening scenes on a Mac

`qa/macos.sh --scenes` builds the release app, then opens it with `--pose scene`, muted, with a throwaway profile and made-up music: the Sleeve, Still Water and Painted Wall in a large window, and Painted Wall at 320x400, under 4 minutes in all. It waits while the Mac is hot, takes one picture of each scene if the Terminal may already record the screen (else it asks two questions), and names the folder to send back, `qa/out/scene-mac`. `verdict.txt` there says which limit each number was held against. Graphics time cannot be measured on a Mac. `qa/scene-mac-test.py` checks the judgement on any computer.

## Silent Mac preview

Run `qa/macos.sh --pack` on Linux with Python 3, Pillow and FFmpeg. It puts the current Cargo workspace, including uncommitted sources, and 40 synthetic albums in `qa/out/phlow-macos.tar.gz`.

On an Apple Silicon Mac with Rust, the macOS SDK and a graphical login, extract the archive in a fresh directory and run the preview.

```sh
tar -xzf phlow-macos.tar.gz
cd phlow-macos
qa/macos.sh
```

Use `qa/macos.sh --build-only` for a build without a window. For a short automated check, `qa/macos.sh --smoke` opens Songs in Glass and Flat, each with a fresh database. Each window must report 240 new tracks and a settled frame within 60 seconds. Keep the screen awake and visible. The check confirms that GPUI has text support enabled, but a person still needs to check legibility.

The interactive run opens Glass first and Flat after the first window closes. Both use the same temporary settings and library database. Try the window and the playback controls before closing the windows. The script removes the temporary profile on exit.

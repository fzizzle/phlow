<div align="center">

<img src="assets/logo/phlow-app-icon.svg" width="96" alt="Phlow logo: a wave cut through a record">

# Phlow: an immersive music player in Rust and GPUI

Cover flow, listening views that move with the music, and a library made for local files. For Linux, with an Apple Silicon Mac preview.

[![Tests](https://github.com/fzizzle/phlow/actions/workflows/tests.yml/badge.svg)](https://github.com/fzizzle/phlow/actions/workflows/tests.yml)
[![Rust](https://img.shields.io/badge/Rust-2024_edition-b7410e?logo=rust)](Cargo.toml)
[![GPUI](https://img.shields.io/badge/UI-GPUI_0.3-5b5bd6)](https://github.com/zed-industries/gpui)
[![Licence: GPL-3.0-or-later](https://img.shields.io/badge/licence-GPL--3.0--or--later-2b7a4b)](LICENSE)

<picture><source media="(prefers-reduced-motion: reduce)" srcset="docs/images/albums.jpg"><img src="docs/images/cover-flow.webp" alt="Phlow's cover flow in motion: records glide past one by one and then in a quick run, the front one spotlit in full colour, while the window's light takes the colours of its cover"></picture>

</div>

> [!NOTE]
> Phlow is in an early stage of development. It plays, browses and searches real libraries, but there are no packaged releases yet, and things will change.

## What it does

- **Cover flow for records.** Flick through your albums like a stack of CDs. The whole window takes its light from the record in front.
- **Listening views.** Press <kbd>F</kbd> and the player steps back. The cover's lines spread across the room, it stands on a lake while the day passes, or a wall is painted in its colours, all following the song.
- **Made for local files.** Phlow reads the folders you choose and never changes the music in them. It watches them for new songs, and it is built and tested with libraries from a few hundred songs up to 100,000.
- **Gapless playback** of MP3, FLAC, Ogg Vorbis, AAC and WAV, through PipeWire on Linux and Core Audio on a Mac.
- **Search that forgives typing mistakes.** Press <kbd>/</kbd>, type part of a name, and preview a song for 12 seconds before you play it.
- **Everything by keyboard**, with media keys and desktop media controls on Linux.
- **Glass or Flat.** One key changes the window from see-through glass to solid colour. Colours, fonts and motion come from theme files that reload when you save them.

No account, no streaming, and no internet connection needed. If you turn on artist pictures in the settings, Phlow looks them up at MusicBrainz and Wikimedia.

## Listening views

| | |
|---|---|
| <picture><source media="(prefers-reduced-motion: reduce)" srcset="docs/images/still-water.jpg"><img src="docs/images/still-water.webp" alt="Still Water in motion: the cover stands on a lake that mirrors it and ripples, under a low sun"></picture> **Still Water** stands the cover on a lake, and the day passes with the record. | <picture><source media="(prefers-reduced-motion: reduce)" srcset="docs/images/overtones.jpg"><img src="docs/images/overtones.webp" alt="Overtones in motion: coloured lines from the edges of the cover sway across the window"></picture> **Overtones** draws the lines and colours of the cover out across the room. |
| <picture><source media="(prefers-reduced-motion: reduce)" srcset="docs/images/line-by-line.jpg"><img src="docs/images/line-by-line.webp" alt="Line by Line in motion: the cover drawn as rows of ridges, with a small light travelling along them as the song plays"></picture> **Line by Line** draws the cover in lines that rise with the recording. | <picture><source media="(prefers-reduced-motion: reduce)" srcset="docs/images/painted-wall.jpg"><img src="docs/images/painted-wall.webp" alt="Painted Wall in motion: the cover hangs on a wall of broad brush strokes as the light on it slowly shifts"></picture> **Painted Wall** paints the room in the colours of the record as the song goes on. |

## Songs, artists and the Flat finish

| | | |
|---|---|---|
| <img src="docs/images/songs.jpg" alt="The songs table under a strip of all covers"> | <img src="docs/images/artists.jpg" alt="The list of artists in large type"> | <img src="docs/images/flat.jpg" alt="Cover flow in the Flat finish, in solid colours"> |

The records in these pictures are published under Creative Commons licences. [Thank you to their artists](docs/images/CREDITS.md).

## Install

There are no packages yet, so Phlow is built from source with a current stable [Rust](https://rustup.rs) (tested with 1.100).

**Linux**, with Wayland, PipeWire and a Vulkan driver:

```sh
git clone https://github.com/fzizzle/phlow.git
cd phlow
packaging/install.sh
```

This installs Phlow for the current user in `~/.local`, without root. `packaging/install.sh --uninstall` removes it and leaves your settings and music alone. The build needs clang and the development files of PipeWire, Wayland, xkbcommon, xcb and fontconfig. On Ubuntu these are:

```sh
sudo apt install clang libclang-dev libpipewire-0.3-dev libspa-0.2-dev libwayland-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libx11-xcb-dev libfontconfig1-dev
```

**Mac with Apple Silicon** (preview), with Xcode's command line tools:

```sh
qa/macos.sh --build-only
```

Then open `packaging/Phlow Music.command` in Finder and choose a music folder.

## First steps

Phlow looks for music in `~/Music`. Choose other folders in the settings, behind the gear or with <kbd>Ctrl</kbd>+<kbd>,</kbd>.

| Key | |
|---|---|
| <kbd>1</kbd> <kbd>2</kbd> <kbd>3</kbd> | Albums, Artists, Songs |
| <kbd>/</kbd> | Search |
| <kbd>Space</kbd> | Play or pause |
| <kbd>F</kbd>, then <kbd>V</kbd> | Listen, then go to the next listening view |
| <kbd>Q</kbd> | Queue |
| <kbd>F8</kbd> | Glass or Flat |
| <kbd>F10</kbd> | Experiments: newer features you can switch on one by one |
| <kbd>?</kbd> | All shortcuts |

[Trying the experiments](docs/experiments.md) describes the newer features and the listening views in detail.

## Where it is going

**MP3 player sync is in development:** plug in a player, see what will change, and copy it in one step, with players that run Rockbox first. More built-in themes and screen reader support come with it. The [roadmap](docs/roadmap.md) has the details, and [known issues](docs/known-issues.md) lists what does not work yet.

## How it is built

Phlow is a native app in Rust, drawn on the graphics card with [GPUI](https://github.com/zed-industries/gpui), the UI framework behind the Zed editor. Audio is decoded with [Symphonia](https://github.com/pdeljanov/Symphonia), and the listening scenes are wgpu shaders that run inside GPUI's own renderer. [Architecture](docs/architecture.md) explains the parts, and [Live pictures](docs/live-pictures.md) explains how the shaders got into GPUI.

Bug reports and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) says how to build, test and send a change.

## Licence

Phlow is free software under the [GNU General Public License](LICENSE), version 3 or later: you may use, change and share it, and versions you pass on have to stay open too. The two folders in [`vendor/`](vendor) are changed copies of GPUI's renderers under the Apache License 2.0.

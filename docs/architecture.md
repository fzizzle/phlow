# Architecture

Phlow is a Cargo workspace of seven crates. The interface depends on the engines, and no engine knows the interface.

| Crate | What it does |
|---|---|
| `phlow-app` | The `phlow` program: command line, config file, what is remembered between runs, and the ties to the desktop (media keys, sleep lock, portal settings, battery) |
| `phlow-ui` | Everything on screen, drawn with GPUI: cover flow, artists, songs, search, queue, settings and the listening views |
| `phlow-library` | Scanning and watching folders, tags, covers and their colours, artist pictures, sorting and search, kept in SQLite |
| `phlow-audio` | Decoding with Symphonia, the queue, gapless playback, and the PipeWire and Core Audio outputs |
| `phlow-scenes` | The painted scenes of the listening views: shaders and what drives them. Knows nothing of GPUI |
| `phlow-live` | Shows the pictures of those shaders as ordinary GPUI images |
| `phlow-theme` | Theme files, colours derived from a few base colours, and contrast checks |

`vendor/` has changed copies of GPUI's two renderers. Each README there lists every change, and [Live pictures](live-pictures.md) explains why they are needed.

## Decisions that shape the code

- **The window never waits.** Scanning, decoding, cover work and shader builds run on threads of their own and send finished results to the window. Views read an immutable snapshot of the library.
- **Music files are only read.** What Phlow knows about them lives in its own database and settings. No code path writes into a music folder.
- **Nothing moves, nothing draws.** An idle window renders no frames, and a playing one redraws only when its progress line has moved far enough to see.
- **A scene may fail alone.** An error in a shader or on the graphics card ends that picture, and the app shows a still ground in its place.

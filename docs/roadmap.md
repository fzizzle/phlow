# Roadmap

Phlow is in an early stage. The order can change, and there are no dates.

## Done

- Playing, browsing and searching a local library on Linux: cover flow, artists, songs, a queue, gapless playback, media keys and theme files.
- Glass and Flat, two finishes that work with every theme.
- The listening views: Sleeve, Overtones, Line by Line, Still Water and Painted Wall.
- A preview for Macs with Apple Silicon.

## In development: MP3 player sync

Plug in a portable player, see what will change, and copy it in one step. Players that run Rockbox come first, because Rockbox reads ordinary music files and builds its own database.

The part that recognises a player, compares it with the library and plans the copy is written and tested, and there is a first version of its page. Neither is in this repository yet. Carrying out the plan, which is the first part that writes to a player, comes next. It is built so that Phlow shows the plan first and asks before it replaces or removes anything it did not put there.

## Next

- **More themes** to choose from in the app, light ones included, each checked for readable contrast in Glass and in Flat.
- **Accessibility.** A screen reader can read and use every view, text can be made larger, and there is a high-contrast theme. Keyboard control and reduced motion exist already.
- **Weaker computers.** Measure Phlow on old and small machines, fix what a person would notice, and say what it needs.
- **More formats.** Opus and Apple Lossless files are not played yet.

## Later

- Packages for Linux, and a signed app for the Mac with media keys and Now Playing.

# Known issues

Smaller things that are known and not fixed yet. None of them loses or damages data. Fixes are welcome.

## Library and files

- A song file that makes one of the reading libraries crash would stop the import, or playback, until Phlow is started again. No such file is known.
- If `art.db`, which only keeps the covers, is already damaged when Phlow starts, no music shows at all (`engine.rs`).
- Songs that could not be read are counted by the scan and shown nowhere.
- A music folder that is not there is mentioned in the settings, and elsewhere only while the library has no songs at all.
- While a server that is mounted inside a music folder is dead, the whole folder counts as not there. Its songs stay, and new ones come when the server answers again.
- A damaged file whose reading takes more than ten seconds makes its folder count as not there for a few seconds, once after each start (`drive.rs`).
- An album whose songs name no album artist can keep the artist or the grouping it had, after a song came or left. A new library would show it differently.
- Apple Lossless songs in `.m4a` are listed and cannot play; Symphonia's `alac` feature would add them.
- `--library X` without `--data` uses the normal database, and the normal songs are marked as gone until the next normal start.
- Songs whose file names are not valid UTF-8 are listed and cannot be opened.
- Links to folders or songs inside a music folder are not followed, and nothing says so.
- On a Mac a change that is of no concern, to a file that was new or changed seconds before, starts one more scan (`watch.rs`).
- Two Phlows that start at the same time on a new library can collide, and one shows an error (`db.rs`).

## Sound and desktop

- If PipeWire stops the stream because no output is left, the position may run on in silence.
- A session bus that hangs for more than 2 s once turns the media keys off until Phlow is started again (`mpris.rs`).
- An MP3 of changing bit rate without a header can report an error at its normal end, if its length was guessed more than twice too long (`decode.rs`).
- An MP3 of changing bit rate without a header can play longer than its guessed length. The position is held at that length, so the playbar and a listening scene stand still until the song ends (`root/player.rs`, `phlow-scenes/src/feed.rs`).
- Symphonia's faster `opt-simd` code is not used. Measure it first.

## Window

- Each song that fails also searches the whole queue for its name, though the message names only the first (`root/player.rs`, `root/status.rs`).
- The message that there is no music is drawn in every view, so also over the cover of the listening view (`root/status.rs`).
- The progress line redraws the whole window for every pixel it moves, so a short song costs 3 to 4 times the processor time of a usual one.
- Phlow used 291 MiB with 3,100 songs, where the target is 250; covers were 127 MiB of it. They are held to 24 MiB since 26 December 2026, and [the Mac](mac/performance.md#memory-26-december-2026) comes to 149 MB. Linux has not been measured since.
- A long title goes on two lines only at a space, so a long Chinese or Japanese one is cut although there is room (`two_lines` in `text.rs`).
- At half and full screen a single refresh is skipped now and then. The cause is not known.
- In some windows, 892x700 for one, the list of shortcuts ends in the middle of the song's name in the playbar (`help.rs`).
- At 320x400 the large title in the sleeve view is cut by the edge of the list (`groove.rs`).
- The icon left of "Queue" in the sleeve view stands 2 px outside the cover (`root/listening/immersive.rs`).

## Code

- Test hooks are part of the shipped library and sound code: `TestGate`, `EngineHooks`, `spawn_with_hooks`, `sink::testing`, the `wakes` counter and the `synthetic` module.
- The code for the QA poses is in the shipped program (`root/{probe,poses,tour,typing}.rs` and `cost.rs`); it could go behind a cargo feature.
- `BenchSettings.scenario` is never read, and the bench prints only the time of the first frame (`shell.rs`).
- Used only by tests or by nothing: `Browse::album_ids_in_scope`, `Browse::key`, `Browse::key_at`, `SearchSession::activate_selected`, `UploadBudget::admit` and `UploadBudget::evict_cover`.
- The small covers are made in two places: `deck_thumb` (`root/player.rs`) and `thumbs::thumb` (`root/thumbs.rs`).
- The colour of the missing disc is written out in four files beside its constant (`root/stack.rs`).

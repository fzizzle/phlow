# Trying the experiments

New listeners start with Glass and eight features enabled. **Recommended**
selects Drawn playbar, One Key, Keep my place, Forgiving search, Queue tools, Records
under artists, Key hints and Import feedback. You can turn on Ribbon pulse, Refile albums, Immersive Listening and Wall of covers individually.

Press **F10** to choose features, then **F9** to compare your set with the
original player. Phlow remembers both the set and which side you last used.
An existing choice, including All off, takes precedence over the starting set.

## The controls

| Do this | What happens |
| --- | --- |
| **F10**, or **Experiments** in the settings | Opens or closes the Experiments panel |
| Click a row in the panel | Turns that experiment on or off at once |
| **F9**, from any view and also while you search | Goes back and forth between **Current** and **With experiments** |
| **Current** / **With experiments** at the top of the panel | The same as F9 |
| **All on** | Enables all twelve features |
| **Recommended** | Restores the eight starting features |
| **All off** | Clears your selection and returns to Current |

- F9 never changes what you chose. While you are on Current, your choices stay in
  the panel, dimmed.
- Turning an experiment on while you are on Current also switches to With
  experiments, so you see what you chose.
- With nothing chosen there is nothing to compare, so F9 opens the panel.
- If the panel is closed, F9 shows the switch at the top right for a moment to
  say which side you are on.
- Open the panel with F10 to control it with the keyboard. Use ↑/↓ to move,
  Space or Enter to toggle a row, ←/→ to compare, and Esc to close. Open it
  with a click from the settings instead to keep using player shortcuts while the
  panel stays open. The settings are behind the gear, or Ctrl+, (Cmd+, on a Mac).

Switching back to Current keeps the queue, song and undo history. Changing the
queue or moving to a different song with Queue tools off clears that history.
The return point for `.` is cleared. Albums goes back to title order, open
artist records fold away, and Songs shows the whole table again. A search
preview ends and the previous song resumes if it was playing.

## Glass and Flat

Press **F8** from any view, or use the **Glass** / **Flat** switch at the top of the
F10 panel or **Finish** in the settings, to change what the window is made of. It is separate from the
experiments. F9 and all three presets leave it alone. All twelve features work in both.
Changing it keeps your song, queue and place. Glass is the default, and Phlow
remembers your choice.

Flat has no blur, light or reflections, only solid colours taken from the covers:

- The page has the colour of the record you are looking at. The playbar has the
  colour of the record you are hearing, and so does the playing song in a list.
  The queue rises out of the playbar, and Listening is that colour all over.
- The upper edge of the playbar is the song. Drag anywhere along it to seek. With
  **Drawn playbar** on, its row of lines does this instead.
- A line under an icon marks the view you are in. With **One Key**, a shaded
  button marks it instead. A solid block marks a choice or the song that plays,
  and a double outline shows where the keyboard is.
- With a light theme the page is paper and the ink is dark. Glass is a dark room with
  light ink in every theme, and takes only the accent of a light one, lighter where it
  could not be seen.

`--finish flat` or `--finish glass` starts Phlow in one of them. The choice is kept
as `finish` in `state.toml`.

## What to try

| In the panel | What to try |
| --- | --- |
| Drawn playbar | The song is a row of lines, as tall as the song is loud there, bright up to where it plays. Point to see a time, drag to seek, and pull up while you drag for up to 8× finer control. Esc restores the starting position. With the lines focused, ←/→ seek 5 seconds and ↑/↓ seek 1 second. |
| One Key | The three views sit in the centre. Move the pointer or Tab between the playback buttons. A single matte key follows you and rests on Play. |
| Ribbon pulse | With Drawn playbar on, pause and resume a song. A brief highlight spreads through the lines from the place that plays. Turn off just this row to keep One Key without the pulse. Reduced motion skips the pulse. |
| Refile albums | Click the year, genre, cover colour or length under a record. Its neighbours change while it stays in front. Click the same detail again or press Esc to restore title order. In short windows, use the Sort button to cycle through the available orders. |
| Keep my place | Switch views with 1, 2 and 3. Press `.` to visit the playing record, then `.` again to return. |
| Forgiving search | Press `/` and type a misspelling or initials. Press Ctrl+Enter or click the speaker for a 12-second preview. With Queue tools on, click the adjacent Play next button or press Shift+Enter to put just that song next. |
| Queue tools | Select a song and press Shift+Enter to play it next. Press Q to see the finish time. Drag an upcoming song or use Shift+↑/↓ to move it. N moves it to the front. Ctrl+Z undoes an edit. |
| Immersive Listening | Choose a view by its picture below the switch: **Sleeve**, **Overtones**, **Line by Line**, **Still Water** or **Painted Wall**. Start a song and press F. Press Q to see the queue, then Q again to close it. |
| Records under artists | Press 2, then Enter to unfold an artist’s records. Use ←/→ to choose one and Enter to open it. Esc folds the records away when you’re back in the directory. |
| Wall of covers | Press 3. Click the chevron to enlarge the covers or the rainbow to sort by colour. Point at the strip and a lens opens there with whole covers, naming the song and record under the pointer. Click to select that song, or drag across several to keep only those in the table. If the filter excludes the selected song, the first visible result becomes the selection. Esc goes back one step. |
| Key hints | Hold Alt to reveal shortcuts. Press `?` for the shortcut list. In Albums, click Illustrated keyboard or press F1 when there is room. |
| Import feedback | Try a fresh scan with a separate data folder. The first records become playable as the scan continues. Use **See which** for unreadable files and **Look again** to retry a missing folder. |

In Songs, the filtered table determines what plays. Press Enter on a song
to play from that row in the filtered list, or Shift+Enter with **Queue tools**
on to put only that song next. To filter by keyboard, Tab to the covers,
move between groups with ←/→, and press Enter to keep a group.

## Comparing Listening artwork

Open **F10**, or the settings, and choose a view by its picture. Selecting a style enables Immersive
Listening. Close the panel, then press **F** while a song is playing. Changing
styles keeps the song, play position, queue and your usual playbar. Phlow
remembers the last style even if you turn the experiment off.

- **Overtones** extends the lines and colours of the cover out across the room.
  Click the artwork to pause or resume. Drag horizontally to preview a time
  and release to seek.
- **Line by Line** draws the full cover in lines that rise with the recording.
  A small light shows where the music is. Click to pause or resume. The cover
  lies flat while the music rests. Point at a line to see its time. Drag to
  take the wave with you, and release to seek. After a jump, **B** goes back
  for 12 seconds. The lines rise once Phlow has listened to the song in the
  background.
- **Still Water** stands the cover on a lake, and the day passes with the record.
  Rings and drops come with the sound. Click the cover to pause or resume, or the
  water for a drop. The title shows once the controls have gone.
- **Painted Wall** paints the record in thick strokes of its colours as the song
  goes on. The light follows the pointer.
- **Sleeve** keeps the original album view. Here **G** shows or hides the
  grooves. Drag the needle to seek. After a jump, **B** returns to the previous
  position for 12 seconds.

**V** goes to the next view while you listen, and after the last to the first
again. **Q** opens the queue. **Esc** during a drag cancels the seek.
**← →** seek five seconds and **↑ ↓** adjust volume when the artwork has
focus. Press **?** for shortcuts. Controls fade after a few quiet
seconds while music plays. Move the pointer or press a key to bring them back.
The first click when the controls are hidden only wakes them. **F** or **Esc**
leaves Listening.

## A quick comparison

1. Play an album, then browse to another one.
2. Press F10 and turn on one experiment.
3. Press F9 a few times. Compare the same song, queue and record with the
   experiment on and off.
4. Close Phlow and open it again. The same experiments are chosen, on the same
   side of the switch.

For a combined test, choose **Drawn playbar**, **Keep my place**, **Forgiving
search** and **Queue tools**. While one record plays, browse to a different
one. The played lines should keep the playing cover's colours. Press `/`, misspell a
song title and select the song. Use Ctrl+Enter to preview it, then Ctrl+Enter
again to return. Shift+Enter puts just that song next. Press Esc to clear the
query and Esc again to close search. Press Q to check the queue, then Ctrl+Z
to undo the addition. Close the queue and press `.` twice to visit the playing
record and return.

## Trying it apart from your own player

Use a separate `--data` folder to isolate the library index, experiment choices
and volume. The config file is shared.

    target/release/phlow --mute --data /tmp/phlow-try --library /path/to/some/music

To try the recommended set for one run, use this command.

    target/release/phlow --experiments playbar,controls,navigation,search,queue,artists,help,import

To add Ribbon pulse to the recommended set for a run, use this command.

    target/release/phlow --experiments playbar,controls,navigation,search,queue,artists,help,import,pulse

`--experiments all`, or names such as `--experiments playbar,search`, turns those
on for a run in place of what was remembered. The names are `playbar`, `albums`,
`navigation`, `search`, `queue`, `listening`, `artists`, `songs`, `help` and
`import`, plus `controls` for One Key and `pulse` for Ribbon pulse. It also works
with `--pose`, which remembers nothing. Use `overtones` or `line-by-line` in
place of `listening` to try either style directly. For example, start with
`--experiments playbar,controls,overtones` to include Drawn and One Key.

The choice is kept in `state.toml`, in the table `[experiments]`. Deleting that
table restores the recommended set. Use All off to save an empty choice.

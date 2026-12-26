//! The Songs table in a test window: the way in, its headers, its keys, what a
//! press plays, and what stays in place when the order or the library changes.

use super::*;
use crate::songs::{Cell, Sheet};
use crate::state::View;
use phlow_audio::{AudioCmd, QueueItem};
use phlow_library::{Column, SortKey};

/// `n` records "A00", "A01"… by artists "Z00"… the other way round, of three
/// songs each, so that titles and the library's own order disagree.
pub(super) fn many(n: usize, generation: u64) -> Arc<Snapshot> {
    let names: Vec<(String, String)> = (0..n).map(|i| (format!("A{i:02}"), format!("Z{:02}", n - i))).collect();
    let all: Vec<_> = names.iter().enumerate().map(|(i, (t, a))| (t.as_str(), a.as_str(), 3, Some(1970 + i as i32 % 7))).collect();
    dated(&all, generation)
}

impl App<'_> {
    fn sheet(&mut self) -> Sheet {
        self.read(|r| Sheet::new(&frame(r.last_size.0, r.last_size.1)))
    }

    fn title_at(&mut self, row: usize) -> String {
        self.read(|r| r.browse.songs.table().unwrap().song(row).title.to_string())
    }

    /// Title and row of the selected song.
    fn chosen(&mut self) -> (String, usize) {
        let row = self.read(|r| r.browse.songs.selected_row()).expect("a song is selected");
        (self.title_at(row), row)
    }

    /// The middle of the song on `row`, in the window.
    fn song_at(&mut self, row: usize) -> (f32, f32) {
        middle(self.read(|r| r.row_rect(row, &frame(r.last_size.0, r.last_size.1))))
    }

    /// Presses the left button `count` times quickly on `row`.
    fn press_song(&mut self, row: usize, count: usize) {
        let (x, y) = self.song_at(row);
        let (button, position, modifiers) = (MouseButton::Left, point(px(x), px(y)), Modifiers::default());
        for click_count in 1..=count {
            self.cx.simulate_event(MouseDownEvent { button, position, modifiers, click_count, first_mouse: false });
            self.cx.simulate_event(MouseUpEvent { button, position, modifiers, click_count });
        }
        self.cx.run_until_parked();
    }

    fn click_head(&mut self, column: Column, shift: bool) {
        let (sheet, cells) = (self.sheet(), self.sheet().heads());
        let cell = cells.into_iter().find(|c| c.column == column).unwrap();
        let at = point(px(sheet.panel.x + cell.x + cell.w / 2.0), px(sheet.panel.y + sheet.head / 2.0));
        let modifiers = if shift { Modifiers::shift() } else { Modifiers::default() };
        self.cx.simulate_click(at, modifiers);
        self.cx.run_until_parked();
    }

    fn keys_of(&mut self) -> Vec<(Column, bool)> {
        self.read(|r| r.browse.songs.keys.iter().map(|k: &SortKey| (k.column, k.descending)).collect())
    }

    /// Titles and start of every queue that was asked for since the last call.
    fn replaced(&mut self) -> Vec<(Vec<String>, usize)> {
        self.read(|r| {
            let title = |t| r.snap.tracks[r.snap.track_by_id(t).unwrap() as usize].title.to_string();
            let all = std::mem::take(&mut *r.sent.borrow_mut());
            all.into_iter()
                .filter_map(|c| match c {
                    AudioCmd::Replace { items, start, play: true } => {
                        Some((items.iter().map(|i| title(i.track)).collect(), start))
                    }
                    _ => None,
                })
                .collect()
        })
    }

    pub(super) fn still(&mut self) {
        for _ in 0..400 {
            self.frame();
            if !self.read(|r| r.songs.scroll.is_moving()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        panic!("the table never rested");
    }

    /// Whether the table has the keyboard.
    fn on_table(&mut self) -> bool {
        let table = self.read(|r| r.songs.focus.clone());
        self.cx.update(|window, _| table.is_focused(window))
    }
}

#[gpui::test]
fn keys_and_buttons_open_the_songs(cx: &mut TestAppContext) {
    let mut app = open(cx, many(40, 1));
    for by_key in [true, false] {
        if by_key { app.tap("3") } else { app.header(Control::Songs) }
        assert_eq!(app.view(), View::Songs);
        assert!(app.on_table(), "the arrows walk the songs");
        assert!(app.read(|r| r.pressed(Control::Songs) && !r.pressed(Control::Albums) && !r.pressed(Control::Artists)));
        assert!(!app.read(|r| r.shown_index()), "letters are for titles and names");
        app.tap("escape");
        assert_eq!(app.view(), View::Albums { scope: None });
        assert!(app.on_covers());
    }
}

/// Where the ear is: there is nothing to search for then.
#[gpui::test]
fn the_table_opens_on_the_song_in_the_deck_and_then_stays_where_it_was(cx: &mut TestAppContext) {
    let mut app = open(cx, many(60, 1));
    let song = app.read(|r| r.snap.tracks[77].id);
    app.status(Some(song), 0);
    app.tap("3");
    let (_, row) = app.chosen();
    assert_eq!(app.read(|r| r.browse.songs.selected), Some(song));
    let (list, y) = (app.sheet().list, app.song_at(row).1);
    assert!((y - list.y - list.h / 2.0).abs() < 1.0, "in the middle: {y} of {list:?}");
    app.scroll(700.0, notch(8.0), Modifiers::default());
    app.still();
    let place = app.read(|r| r.songs.scroll.exact());
    app.tap("1");
    app.tap("3");
    app.frame();
    assert_eq!(app.read(|r| r.songs.scroll.exact()), place);
}

#[gpui::test]
fn a_click_selects_and_a_double_click_plays_the_table_from_there(cx: &mut TestAppContext) {
    let mut app = open(cx, many(40, 1));
    app.tap("3");
    app.tap("home");
    app.still();
    let order: Vec<String> = (0..120).map(|row| app.title_at(row)).collect();
    assert_eq!(order[0], "A39 1", "by artist first");
    let _ = app.replaced();
    app.press_song(4, 1);
    assert_eq!(app.chosen(), (order[4].clone(), 4));
    assert!(app.on_table());
    assert_eq!(app.replaced(), []);
    app.press_song(6, 2);
    assert_eq!(app.replaced(), [(order.clone(), 6)]);
    assert!(app.read(|r| r.browse.explicit_playback()));
    // Enter does the same for the selected one, and only once.
    app.cx.simulate_keystrokes("down enter");
    assert_eq!(app.replaced(), [(order, 7)]);
}

/// The list moved between two quick presses: the second is about another song.
#[gpui::test]
fn two_presses_on_two_songs_play_nothing(cx: &mut TestAppContext) {
    let mut app = open(cx, many(40, 1));
    app.tap("3");
    app.press_song(3, 1);
    let _ = app.replaced();
    let (x, y) = app.song_at(5);
    let (button, position, modifiers) = (MouseButton::Left, point(px(x), px(y)), Modifiers::default());
    app.cx.simulate_event(MouseDownEvent { button, position, modifiers, click_count: 2, first_mouse: false });
    app.cx.simulate_event(MouseUpEvent { button, position, modifiers, click_count: 2 });
    app.cx.run_until_parked();
    assert_eq!(app.chosen().1, 5);
    assert_eq!(app.replaced(), []);
}

#[gpui::test]
fn headers_sort_and_the_selection_stays_on_its_song(cx: &mut TestAppContext) {
    let mut app = open(cx, many(60, 1));
    app.tap("3");
    app.tap("home");
    app.still();
    app.press_song(2, 1);
    let (title, _) = app.chosen();
    assert_eq!(title, "A59 3");
    app.click_head(Column::Title, false);
    app.frame();
    assert_eq!(app.title_at(0), "A00 1");
    assert_eq!(app.chosen(), (title.clone(), 179));
    let (list, y) = (app.sheet().list, app.song_at(179).1);
    assert!(list.contains(420.0, y), "and in view, at {y}");
    app.click_head(Column::Title, false);
    assert_eq!((app.keys_of(), app.chosen()), (vec![(Column::Title, true)], (title.clone(), 0)));
    app.click_head(Column::Year, false);
    app.click_head(Column::Title, true);
    assert_eq!(app.keys_of(), [(Column::Year, false), (Column::Title, false)]);
    assert_eq!((app.title_at(0), app.title_at(3)), ("A00 1".into(), "A07 1".into()));
    assert_eq!(app.chosen().0, title);
    assert!(app.on_table(), "a press leaves the keyboard with the songs");
}

/// Enter plays what was on screen when it was pressed, whatever is being sorted.
#[gpui::test]
fn a_queue_is_the_order_that_shows(cx: &mut TestAppContext) {
    let mut app = open(cx, many(20, 1));
    app.tap("3");
    app.press_song(1, 1);
    let order: Vec<String> = (0..60).map(|row| app.title_at(row)).collect();
    let _ = app.replaced();
    app.root.update(app.cx, |r, cx| {
        r.sort_by(Column::Title, false, cx);
        r.play_songs(1, cx);
    });
    app.cx.run_until_parked();
    assert_eq!(app.title_at(0), "A00 1", "sorted meanwhile");
    assert_eq!(app.replaced(), [(order, 1)]);
}

#[gpui::test]
fn a_queue_that_is_late_gives_way_to_what_was_asked_for_since(cx: &mut TestAppContext) {
    let mut app = open(cx, many(20, 1));
    app.tap("3");
    let _ = app.replaced();
    // Another song of the table, a record, or only a pause.
    app.root.update(app.cx, |r, cx| {
        r.play_songs(1, cx);
        r.play_songs(5, cx);
    });
    app.cx.run_until_parked();
    assert_eq!(app.replaced().iter().map(|(_, start)| *start).collect::<Vec<_>>(), [5]);
    app.root.update(app.cx, |r, cx| {
        r.play_songs(1, cx);
        r.play_album(3, 2);
    });
    app.cx.run_until_parked();
    assert_eq!(app.replaced(), [(vec!["A03 1".into(), "A03 2".into(), "A03 3".into()], 2)]);
    app.root.update(app.cx, |r, cx| {
        r.play_songs(1, cx);
        r.send_audio(AudioCmd::Toggle);
    });
    app.cx.run_until_parked();
    assert_eq!(app.replaced(), []);
    // The volume says nothing about what plays.
    app.root.update(app.cx, |r, cx| {
        r.play_songs(2, cx);
        r.send_audio(AudioCmd::SetVolume(0.5));
    });
    app.cx.run_until_parked();
    assert_eq!(app.replaced().len(), 1);
}

/// What goes to the end of the queue, or out of it, says nothing about what is
/// to play now. It is about the queue that was asked for before it.
#[gpui::test]
fn what_is_added_to_a_queue_that_is_late_comes_after_it(cx: &mut TestAppContext) {
    let mut app = open(cx, many(20, 1));
    app.tap("3");
    let _ = app.replaced();
    let item = |r: &PhlowRoot, n: usize| QueueItem { key: QueueKey(0), track: r.snap.tracks[n].id, path: r.snap.tracks[n].path.clone() };
    let said = |r: &PhlowRoot| -> Vec<&'static str> {
        std::mem::take(&mut *r.sent.borrow_mut())
            .iter()
            .map(|c| match c {
                AudioCmd::Replace { .. } => "replace",
                AudioCmd::Append(_) => "append",
                AudioCmd::Remove(_) => "remove",
                AudioCmd::Toggle => "toggle",
                _ => "other",
            })
            .collect()
    };
    app.root.update(app.cx, |r, cx| {
        r.play_songs(1, cx);
        r.send_queue(AudioCmd::Append(vec![item(r, 0)]));
        r.send_audio(AudioCmd::Remove(QueueKey(9)));
        assert!(said(r).is_empty(), "they wait for the queue they are about");
    });
    app.cx.run_until_parked();
    assert_eq!(app.read(said), ["replace", "append", "remove"]);
    // Nothing is being lined up any more, so nothing waits.
    app.root.update(app.cx, |r, _| {
        r.send_queue(AudioCmd::Append(vec![item(r, 0)]));
        assert_eq!(said(r), ["append"]);
    });
    // When the queue never comes, they are about the one there is.
    app.root.update(app.cx, |r, cx| {
        r.play_songs(1, cx);
        r.send_queue(AudioCmd::Append(vec![item(r, 0)]));
        r.send_audio(AudioCmd::Toggle);
        assert_eq!(said(r), ["append", "toggle"]);
    });
    app.cx.run_until_parked();
    assert_eq!(app.read(said), [""; 0]);
    // Two of them after each other: the last one plays, and has what came after it.
    app.root.update(app.cx, |r, cx| {
        r.play_songs(1, cx);
        r.play_songs(2, cx);
        r.send_queue(AudioCmd::Append(vec![item(r, 0)]));
    });
    app.cx.run_until_parked();
    assert_eq!(app.read(said), ["replace", "append"]);
}

#[gpui::test]
fn songs_that_come_above_do_not_move_the_table(cx: &mut TestAppContext) {
    let small = many(60, 1);
    let mut app = open(cx, small.clone());
    app.tap("3");
    app.tap("home");
    for _ in 0..90 {
        app.cx.simulate_keystrokes("down");
    }
    app.still();
    let (title, row) = app.chosen();
    let before = app.song_at(row);
    // Artists "Z61" and up sort after the others; the selection goes by its ID.
    let names: Vec<(String, String)> = (0..6).map(|i| (format!("N{i}"), format!("A{i}"))).collect();
    let mut all: Vec<_> = names.iter().map(|(t, a)| (t.as_str(), a.as_str(), 3, None)).collect();
    let rows: Vec<(String, String, Option<i32>)> =
        small.albums.iter().map(|a| (a.title.to_string(), a.artist.to_string(), a.year)).collect();
    all.extend(rows.iter().map(|(t, a, y)| (t.as_str(), a.as_str(), 3, *y)));
    app.adopt(dated(&all, 2));
    app.frame();
    assert_eq!(app.chosen(), (title.clone(), row + 18));
    assert_eq!(app.song_at(row + 18), before);
    app.adopt(many(60, 3));
    app.frame();
    assert_eq!((app.chosen(), app.song_at(row)), ((title, row), before));
    // At its top it stays at its top.
    app.tap("home");
    app.still();
    app.adopt(dated(&all, 4));
    app.frame();
    assert_eq!(app.read(|r| r.songs.scroll.exact()), 0.0);
}

/// The same, after the window got rows of another height in another view.
#[gpui::test]
fn songs_that_come_above_do_not_move_the_table_after_a_resize_elsewhere(cx: &mut TestAppContext) {
    let small = many(60, 1);
    let rows: Vec<(String, String, Option<i32>)> =
        small.albums.iter().map(|a| (a.title.to_string(), a.artist.to_string(), a.year)).collect();
    let mut all: Vec<_> = vec![("New", "A", 9, None)];
    all.extend(rows.iter().map(|(t, a, y)| (t.as_str(), a.as_str(), 3, *y)));
    for (from, to) in [((840.0, 1400.0), (420.0, 880.0)), ((420.0, 880.0), (840.0, 1400.0))] {
        let mut app = open(cx, small.clone());
        app.cx.simulate_resize(size(px(from.0), px(from.1)));
        app.tap("3");
        app.tap("home");
        app.root.update(app.cx, |r, _| r.songs.scroll.place(3000.0));
        app.frame();
        let row = app.read(|r| r.browse.songs.first);
        let title = app.title_at(row);
        assert!(row > 40);
        app.tap("1");
        app.cx.simulate_resize(size(px(to.0), px(to.1)));
        app.frame();
        app.adopt(dated(&all, 2));
        app.tap("3");
        app.frame();
        let now = app.read(|r| r.browse.songs.first);
        assert_eq!(app.title_at(row + 9), title);
        assert!(now.abs_diff(row + 9) <= 1, "to {}: {now}, was {row} of {title}", to.0);
    }
}

/// Album and year have no header over rows of two lines.
#[gpui::test]
fn the_keyboard_goes_back_to_the_songs_when_its_header_goes(cx: &mut TestAppContext) {
    let mut app = open(cx, many(40, 1));
    for column in [Column::Album, Column::Year] {
        app.cx.simulate_resize(size(px(840.0), px(1400.0)));
        app.tap("3");
        let head = app.read(|r| r.handle(Tip::Sort(column)));
        app.focus(&head);
        assert!(!app.on_table());
        app.cx.simulate_resize(size(px(700.0), px(1400.0)));
        app.frame();
        assert!(!app.on_table(), "{column:?} still has its header");
        app.cx.simulate_resize(size(px(420.0), px(880.0)));
        app.frame();
        assert!(app.on_table(), "{column:?}");
    }
    // No song, no table, no headers.
    let head = app.read(|r| r.handle(Tip::Sort(Column::Title)));
    app.focus(&head);
    app.adopt(Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 2)));
    app.frame();
    assert!(app.on_table());
}

/// A rescan took the selected song away: the table shows that it has the
/// keyboard, until the arrows select another.
#[gpui::test]
fn the_table_shows_the_keyboard_with_nothing_selected(cx: &mut TestAppContext) {
    let mut app = open(cx, many(40, 1));
    app.tap("3");
    app.tap("home");
    app.frame();
    let ring = |app: &mut App<'_>| app.cx.debug_bounds("songs-ring");
    assert_eq!(app.chosen().0, "A39 1");
    assert_eq!(ring(&mut app), None, "the song has it");
    app.adopt(many(39, 2));
    app.frame();
    assert_eq!(app.read(|r| r.browse.songs.selected), None);
    assert!(app.on_table() && ring(&mut app).is_some());
    // Not for the pointer.
    app.drag(420.0, 700.0);
    app.frame();
    assert_eq!(ring(&mut app), None);
    app.tap("down");
    app.frame();
    assert_eq!((app.chosen().1, ring(&mut app)), (0, None));
}

/// A header brings the selected song into view. What the library does after
/// that does not.
#[gpui::test]
fn a_changed_library_leaves_a_sorted_table_where_it_was_scrolled_to(cx: &mut TestAppContext) {
    let mut app = open(cx, many(60, 1));
    app.tap("3");
    app.tap("home");
    app.click_head(Column::Title, false);
    app.scroll(700.0, notch(-45.0), Modifiers::default());
    app.still();
    let top = app.read(|r| r.songs.scroll.exact());
    let row = app.read(|r| r.browse.songs.first);
    let (title, y) = (app.title_at(row), app.song_at(row).1);
    let (_, chosen) = app.chosen();
    assert!(!app.sheet().list.contains(420.0, app.song_at(chosen).1), "the selected song is out of sight");
    app.adopt(many(60, 2));
    app.frame();
    assert_eq!(app.read(|r| r.songs.scroll.exact()), top);
    assert_eq!((app.title_at(row), app.song_at(row).1), (title, y));
}

#[gpui::test]
fn the_keyboard_walks_the_songs_and_keeps_them_in_view(cx: &mut TestAppContext) {
    let mut app = open(cx, many(60, 1));
    app.tap("3");
    for (key, row) in [("end", 179), ("home", 0), ("down", 1), ("pagedown", 0), ("pageup", 1)] {
        app.tap(key);
        app.still();
        let (list, at) = (app.sheet().list, app.chosen().1);
        if key.starts_with("page") {
            assert!(if key == "pagedown" { at > 20 } else { at == row }, "{key}: {at}");
        } else {
            assert_eq!(at, row, "{key}");
        }
        let r = app.read(|r| r.row_rect(at, &frame(840.0, 1400.0)));
        assert!(r.y >= list.y - 0.5 && r.y + r.h <= list.y + list.h + 0.5, "{key}: {r:?} in {list:?}");
    }
    // Tab leads to the headers, and with Shift Enter adds a column.
    let year = app.read(|r| r.handle(Tip::Sort(Column::Year)));
    app.focus(&year);
    app.tap("enter");
    assert_eq!(app.keys_of(), [(Column::Year, false)]);
    let artist = app.read(|r| r.handle(Tip::Sort(Column::Artist)));
    app.focus(&artist);
    app.tap("shift-enter");
    assert_eq!(app.keys_of(), [(Column::Year, false), (Column::Artist, false)]);
    assert_eq!(app.replaced().len(), 0, "no song was meant");
}

#[gpui::test]
fn the_thumb_goes_through_the_whole_table(cx: &mut TestAppContext) {
    let mut app = open(cx, many(99, 1));
    app.tap("3");
    app.tap("home");
    app.still();
    let thumb = app.read(|r| r.songs_thumb(&frame(840.0, 1400.0))).unwrap();
    let list = app.sheet().list;
    assert!(thumb.h >= 32.0 && thumb.x > list.x + list.w - 16.0, "{thumb:?}");
    assert_eq!(thumb.y, list.y + 4.0, "clear of the line under the headers");
    let (x, y) = middle(thumb);
    app.press(x, y);
    app.drag(x, y + 1.0);
    app.drag(x - 300.0, 2000.0);
    app.frame();
    assert_eq!(app.read(|r| r.songs.scroll.below()), 0.0, "past the end is the end");
    let end = app.read(|r| r.songs_thumb(&frame(840.0, 1400.0))).unwrap();
    assert!((end.y + end.h - list.y - list.h).abs() < 0.01, "{end:?} in {list:?}");
    app.drag(x, y);
    app.frame();
    assert!(app.read(|r| r.songs.scroll.pos()) < 1.0, "and back to where it was held");
    app.release(x, y);
    app.drag(x, 700.0);
    app.frame();
    assert!(app.read(|r| r.songs.scroll.pos()) < 1.0, "let go");
    // A press beside it brings it there. Songs under it are not selected.
    let before = app.chosen();
    app.click((x, list.y + list.h / 2.0));
    app.frame();
    let (pos, below) = app.read(|r| (r.songs.scroll.pos(), r.songs.scroll.below()));
    assert!((pos - below).abs() < 0.05 * (pos + below), "{pos} and {below}");
    assert_eq!(app.chosen(), before);
    // A short list has none.
    app.adopt(many(3, 2));
    app.frame();
    assert!(app.read(|r| r.songs_thumb(&frame(840.0, 1400.0))).is_none());
}

#[gpui::test]
fn two_lines_and_five_columns_keep_the_place(cx: &mut TestAppContext) {
    let mut app = open(cx, many(60, 1));
    app.tap("3");
    app.tap("home");
    app.scroll(700.0, notch(12.0), Modifiers::default());
    app.still();
    let first = app.read(|r| r.browse.songs.first);
    assert!(first > 10);
    for (w, h) in [(420.0, 880.0), (1600.0, 1000.0), (639.0, 900.0), (840.0, 1400.0)] {
        app.cx.simulate_resize(size(px(w), px(h)));
        app.frame();
        let now = app.read(|r| r.browse.songs.first);
        assert!(now.abs_diff(first) <= 1, "{w}: {now}, was {first}");
        let (sheet, deck) = (app.sheet(), frame(w, h).player_top);
        assert!(sheet.panel.y + sheet.panel.h < deck);
        assert_eq!(sheet.two_lines, w < 640.0);
    }
}

/// A window without a header for the year still says that it sorts first.
#[gpui::test]
fn a_column_that_sorts_out_of_sight_shows_in_the_headers(cx: &mut TestAppContext) {
    let mut app = open(cx, many(40, 1));
    app.tap("3");
    app.click_head(Column::Year, false);
    app.click_head(Column::Title, true);
    let order: Vec<String> = (0..120).map(|row| app.title_at(row)).collect();
    let shown = |app: &mut App<'_>| -> Vec<(Column, Option<String>)> {
        app.read(|r| r.heads_shown().map(|(cell, number)| (cell.column, number)).collect())
    };
    let one = |n: &str| Some(n.to_owned());
    let wide = [(Column::Title, one("2")), (Column::Artist, None), (Column::Album, None), (Column::Year, one("1")), (Column::Duration, None)];
    assert_eq!(shown(&mut app), wide);
    app.cx.simulate_resize(size(px(420.0), px(880.0)));
    app.frame();
    let compact = [(Column::Title, one("2")), (Column::Artist, None), (Column::Year, one("1")), (Column::Duration, None)];
    assert_eq!(shown(&mut app), compact);
    assert_eq!((0..120).map(|row| app.title_at(row)).collect::<Vec<_>>(), order);
    // It is a header like the others, and has the keyboard as long as it sorts.
    let year = app.read(|r| r.handle(Tip::Sort(Column::Year)));
    app.focus(&year);
    app.frame();
    assert!(!app.on_table());
    let at = middle(app.read(|r| r.head_rect(Column::Year, &frame(420.0, 880.0))).unwrap());
    app.cx.simulate_click(point(px(at.0), px(at.1)), Modifiers::shift());
    app.cx.run_until_parked();
    assert_eq!(app.keys_of(), [(Column::Year, true), (Column::Title, false)]);
    app.focus(&year);
    app.click_head(Column::Title, false);
    app.frame();
    assert_eq!(shown(&mut app), [(Column::Title, None), (Column::Artist, None), (Column::Duration, None)]);
    assert!(app.on_table(), "its header is gone");
    // Every key there can be, down to the narrowest window.
    for (column, shift) in [(Column::Artist, false), (Column::Duration, true)] {
        app.click_head(column, shift);
    }
    app.root.update(app.cx, |r, cx| {
        r.sort_by(Column::Album, true, cx);
        r.sort_by(Column::Year, true, cx);
    });
    for w in [420.0, 380.0, 340.0, 320.0] {
        app.cx.simulate_resize(size(px(w), px(880.0)));
        app.frame();
        let cells: Vec<Cell> = app.read(|r| r.heads_shown().map(|(cell, _)| cell).collect());
        assert!(cells.windows(2).all(|c| c[0].x + c[0].w <= c[1].x), "{w}: {cells:?}");
        assert!(w < 420.0 || cells.len() == 5, "{w}: {cells:?}");
    }
}

/// A message stands between the groups of the header, or takes room over the
/// deck: it never covers a song.
#[gpui::test]
fn a_message_covers_no_song(cx: &mut TestAppContext) {
    let mut app = open(cx, many(60, 1));
    app.tap("3");
    app.tap("home");
    let long = format!("Theme not loaded: {}", "a reason that goes on and on ".repeat(12));
    for (w, h) in [(1600.0, 1000.0), (840.0, 1400.0), (420.0, 880.0), (320.0, 560.0)] {
        app.cx.simulate_resize(size(px(w), px(h)));
        app.root.update(app.cx, |r, _| r.songs.scroll.place(700.0));
        app.frame();
        let f = frame(w, h);
        let (full, first) = (Sheet::new(&f), app.read(|r| r.browse.songs.first));
        for words in ["The folder is gone", long.as_str()] {
            app.root.update(app.cx, |r, cx| {
                r.show_toast(words.into(), cx);
                cx.notify();
            });
            app.frame();
            let b = app.cx.debug_bounds("toast").expect("a message");
            let (left, top): (f32, f32) = (b.left().into(), b.top().into());
            let (right, bottom): (f32, f32) = (b.right().into(), b.bottom().into());
            let (now, hl) = (app.read(|r| r.sheet_in(&f)), header_layout(&f, false));
            assert!((33.0..=35.0).contains(&(bottom - top)), "{w}: one line, {top} to {bottom}");
            if w > 600.0 {
                assert_eq!(now, full);
                assert!(bottom <= full.panel.y && top >= hl.left.y, "{w}: {top} to {bottom}");
                let (from, to) = (hl.left.x + hl.left.w, hl.search.x);
                assert!(left >= from + 12.0 && right <= to - 12.0, "{w}: {left} to {right} in {from} to {to}");
                assert!((left + right - from - to).abs() < 2.0, "{w}: in the middle");
            } else {
                assert_eq!(now, full.shortened(42.0));
                let end = now.panel.y + now.panel.h;
                assert!(top >= end + 7.0 && bottom <= f.player_top - 8.0, "{w}: {top} to {bottom} under {end}");
                assert!(left >= 12.0 && right <= w - 12.0);
            }
            assert_eq!(app.read(|r| (r.songs.scroll.exact(), r.browse.songs.first)), (700.0, first), "{w}");
        }
        // It goes, and the table has its place back.
        app.root.update(app.cx, |r, cx| {
            r.toasts = Default::default();
            cx.notify();
        });
        app.frame();
        assert_eq!(app.read(|r| r.sheet_in(&f)), full);
    }
    // Search grows over the header, and the message makes way.
    app.cx.simulate_resize(size(px(840.0), px(1400.0)));
    app.root.update(app.cx, |r, cx| r.show_toast("The folder is gone".into(), cx));
    app.tap("/");
    app.frame();
    let top: f32 = app.cx.debug_bounds("toast").unwrap().top().into();
    let s = app.read(|r| r.sheet_in(&frame(840.0, 1400.0)));
    assert!(top >= s.panel.y + s.panel.h, "{top}");
}

impl App<'_> {
    fn say(&mut self, words: Option<&'static str>) {
        self.root.update(self.cx, |r, cx| {
            match words {
                Some(words) => r.show_toast(words.into(), cx),
                None => r.toasts = Default::default(),
            }
            cx.notify();
        });
        self.frame();
    }

    /// Whether the selected song is whole between the headers and the end of
    /// the table, as it stands with or without a message.
    fn chosen_shows(&mut self) -> bool {
        let row = self.chosen().1;
        self.read(|r| {
            let f = frame(r.last_size.0, r.last_size.1);
            let (list, at) = (r.sheet_in(&f).list, r.row_rect(row, &f));
            at.y >= list.y - 0.5 && at.y + at.h <= list.y + list.h + 0.5
        })
    }
}

#[gpui::test]
fn the_table_glides_to_its_end_when_a_message_goes(cx: &mut TestAppContext) {
    let mut app = open(cx, many(60, 1));
    app.cx.simulate_resize(size(px(420.0), px(880.0)));
    app.tap("3");
    app.tap("end");
    app.still();
    app.say(Some("The folder is gone"));
    app.still();
    let before = app.read(|r| (r.songs.scroll.exact(), r.songs.scroll.below()));
    assert_eq!(before.1, 0.0);
    app.say(None);
    let mut last = app.read(|r| r.songs.scroll.exact());
    assert!((before.0 - last).abs() < 4.0, "{last}, was {}", before.0);
    while app.read(|r| r.songs.scroll.is_moving()) {
        std::thread::sleep(Duration::from_millis(4));
        app.frame();
        let now = app.read(|r| r.songs.scroll.exact());
        assert!(now <= last, "only up");
        last = now;
    }
    assert!((before.0 - last - 42.0).abs() < 0.01, "{last}, was {}", before.0);
    assert!(app.chosen_shows());
}

#[gpui::test]
fn a_message_leaves_the_selected_song_in_view(cx: &mut TestAppContext) {
    let mut app = open(cx, many(60, 1));
    app.cx.simulate_resize(size(px(420.0), px(880.0)));
    app.tap("3");
    app.tap("home");
    app.still();
    // The last song that is whole, with the list between two rows.
    app.root.update(app.cx, |r, cx| {
        let s = r.sheet_in(&frame(420.0, 880.0));
        r.songs.scroll.place(s.span(20).1 - f64::from(s.list.h) + 4.0);
        let id = r.browse.songs.table().unwrap().song(20).id;
        r.browse.songs.select(id);
        cx.notify();
    });
    app.frame();
    assert!(app.chosen_shows());
    let before = app.read(|r| r.songs.scroll.exact());
    app.say(Some("The folder is gone"));
    assert!(app.read(|r| r.songs.scroll.exact()) - before < 20.0, "no jump");
    app.still();
    assert!(app.chosen_shows(), "over the message");
    // One that has room stays, and so does one that was out of view.
    app.say(None);
    app.still();
    for row in [14, 60] {
        app.root.update(app.cx, |r, _| {
            let id = r.browse.songs.table().unwrap().song(row).id;
            r.browse.songs.select(id);
        });
        let before = app.read(|r| r.songs.scroll.exact());
        app.say(Some("The folder is gone"));
        app.still();
        assert_eq!(app.read(|r| r.songs.scroll.exact()), before, "row {row}");
        app.say(None);
        app.still();
    }
}

#[gpui::test]
fn a_song_lights_up_to_its_edge_where_no_thumb_stands(cx: &mut TestAppContext) {
    for (records, scrolls) in [(2, false), (60, true)] {
        let mut app = open(cx, many(records, 1));
        app.tap("3");
        app.tap("home");
        app.still();
        let (s, (_, y)) = (app.sheet(), app.song_at(0));
        let f = frame(840.0, 1400.0);
        assert_eq!(app.read(|r| r.songs_thumb(&f).is_some()), scrolls);
        for (inset, lit) in [(3.0, !scrolls), (17.0, true)] {
            let x = s.list.x + s.list.w - inset;
            let on = app.read(|r| r.row_under(&s, &f, 6, (x, y)));
            assert_eq!(on, lit.then_some(0), "{records} records, {inset} from the edge");
        }
    }
}

#[gpui::test]
fn a_mouse_that_stays_on_a_song_has_nothing_drawn(cx: &mut TestAppContext) {
    let mut app = open(cx, many(60, 1));
    app.tap("3");
    app.tap("home");
    app.still();
    let (told, root) = (Rc::new(std::cell::Cell::new(0)), app.root.clone());
    let count = told.clone();
    app.cx.update(|_, cx| cx.observe(&root, move |_, _| count.set(count.get() + 1)).detach());
    let moves = |app: &mut App, off: f32| {
        let (x, y) = app.song_at(2);
        told.set(0);
        app.cx.simulate_mouse_move(point(px(x + off), px(y)), None, Modifiers::default());
        app.cx.run_until_parked();
        told.get() > 0
    };
    moves(&mut app, 0.0);
    assert_eq!([9.0, 18.0, 27.0].map(|off| moves(&mut app, off)), [false; 3]);
    // The pointer is in no window under a test, so another row is as good as none.
    app.root.update(app.cx, |r, _| r.songs.pointed = Some(1));
    assert!(moves(&mut app, 0.0), "the row that it left goes out at once");
    assert_eq!((moves(&mut app, 9.0), app.read(|r| r.songs.pointed)), (false, None));
}

#[gpui::test]
fn songs_come_and_go_without_one(cx: &mut TestAppContext) {
    let mut app = open(cx, many(3, 1));
    app.tap("3");
    app.frame();
    app.adopt(Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 2)));
    app.frame();
    let _ = app.replaced();
    app.cx.simulate_keystrokes("down enter end");
    assert_eq!((app.view(), app.replaced()), (View::Songs, vec![]));
    app.keys_are_heard();
    app.adopt(many(5, 3));
    app.frame();
    app.tap("down");
    assert_eq!(app.chosen().1, 0);
}

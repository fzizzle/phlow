//! The queue in a window, beside the playing record and over the deck: which
//! occurrence a press or a key is about, and who has the keyboard after it.

use phlow_audio::QueueKey;

use super::super::player::Part;
use super::player::on;
use super::*;
use crate::listening::{popover_close, popover_layout, stage_layout};
use crate::state::View;

const SMALL: (f32, f32) = (840.0, 1400.0);

/// The middle of the `n`th row that shows, counted from the playing song.
fn row(listening: bool, n: usize, upcoming: usize) -> (f32, f32) {
    let f = frame(SMALL.0, SMALL.1);
    let q = if listening { stage_layout(&f, true).queue } else { popover_layout(&f, true, upcoming).queue };
    let top = if n == 0 { q.current_row.unwrap().y } else { q.list.y + (n - 1) as f32 * 56.0 };
    (q.body.x + 120.0, top + 28.0)
}

/// The glyph at the end of that row.
fn remove(listening: bool, n: usize, upcoming: usize) -> (f32, f32) {
    let f = frame(SMALL.0, SMALL.1);
    let q = if listening { stage_layout(&f, true).queue } else { popover_layout(&f, true, upcoming).queue };
    (q.body.x + q.body.w - 26.0, row(listening, n, upcoming).1)
}

impl App<'_> {
    /// Four entries of two songs, the second of them playing.
    fn plays_twice(&mut self) {
        self.queue_is(&["Alpha 1", "Alpha 2", "Alpha 1", "Alpha 2"], 1);
        self.plays(2, "Alpha 2", true, 0);
        let _ = self.sent();
    }

    /// The occurrence that has the keyboard, if the queue does.
    fn walked(&mut self) -> Option<u64> {
        let (list, key) = self.read(|r| (r.queue.focus.clone(), r.queue.on.key));
        self.cx.update(|window, _| list.is_focused(window)).then_some(key).flatten().map(|k| k.0)
    }

    fn shown(&mut self) -> (bool, bool) {
        self.read(|r| (matches!(r.browse.view(), View::Listening { .. }), r.browse.queue_open))
    }

    pub(super) fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }
}

const LISTENING: (bool, bool) = (true, false);
const OPEN: (bool, bool) = (false, true);
const NEITHER: (bool, bool) = (false, false);

#[gpui::test]
fn listening_opens_over_the_records_and_leaves_them_as_they_were(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_album("Alpha");
    app.bring("Delta");
    app.keys("down down");
    assert_eq!(app.focused_song(), Some(1));
    let before = app.read(|r| (r.browse.view().clone(), r.browse.album_target, r.browse.order_rev));

    for (way_in, way_out) in [("f", "f"), ("f", "escape")] {
        app.keys(way_in);
        assert_eq!(app.shown(), LISTENING);
        // None of this is about the records.
        app.keys("left right home");
        app.scroll(MIDDLE, notch(2.0), Modifiers::default());
        app.settle();
        app.keys(way_out);
        assert_eq!(app.shown(), NEITHER);
        assert_eq!(app.read(|r| (r.browse.view().clone(), r.browse.album_target, r.browse.order_rev)), before);
        assert_eq!((app.front(), app.focused_song()), ("Delta".into(), Some(1)), "and the keyboard is back");
    }

    // The same from the deck, which has the only button for it.
    app.press_part(Part::Expand);
    assert_eq!(app.shown(), LISTENING);
    assert_eq!(app.tip(Part::Expand), "Leave listening mode");
    app.press_part(Part::Expand);
    assert_eq!(app.shown(), NEITHER);
    assert_eq!(app.tip(Part::Expand), "Open listening mode");
    app.press_part(Part::Expand);
    let settings = header_layout(&frame(SMALL.0, SMALL.1), false).controls.last().unwrap().1;
    app.click(middle(settings));
    app.cx.run_until_parked();
    assert_eq!(app.shown(), LISTENING, "nothing is over the record");
    app.keys("f");
    assert_eq!(app.sent(), [""; 0], "no sound heard of it");
}

#[gpui::test]
fn the_header_is_gone_while_listening(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_album("Alpha");
    let artists = header_layout(&frame(SMALL.0, SMALL.1), false).controls[1].1;
    app.keys("f");
    app.click(middle(artists));
    app.cx.run_until_parked();
    assert_eq!(app.shown(), LISTENING, "there is nothing to press");
    app.keys("2");
    assert_eq!(app.read(|r| r.browse.view().clone()), View::Artists, "but its keys go there");
}

#[gpui::test]
fn without_a_song_neither_opens(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    for (key, button) in [("f", Part::Expand), ("q", Part::Queue)] {
        app.keys(key);
        assert_eq!(app.shown(), NEITHER, "{key}");
        app.press_part(button);
        assert_eq!(app.shown(), NEITHER, "{button:?}");
    }
}

#[gpui::test]
fn nothing_under_the_open_queue_hears_the_pointer(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_twice();
    let target = app.read(|r| r.browse.album_target);
    app.keys("q");
    app.scroll(MIDDLE, notch(2.0), Modifiers::default());
    app.settle();
    assert_eq!((app.shown(), app.read(|r| r.browse.album_target)), (OPEN, target));
    app.keys("q");
    app.scroll(MIDDLE, notch(2.0), Modifiers::default());
    app.settle();
    assert_ne!(app.read(|r| r.browse.album_target), target, "as it does otherwise");
}

#[gpui::test]
fn the_room_shows_the_record_that_plays_while_listening(cx: &mut TestAppContext) {
    let key = |t: &str| Some(CoverKey(t.len() as u128 * 100 + t.as_bytes()[0] as u128));
    let mut app = open(cx, library(&TITLES, 1, key));
    app.plays_album("Alpha");
    app.bring("Delta");
    assert_eq!(app.read(|r| r.room_art().map(|a| a.key)), key("Delta"));
    app.keys("f");
    assert_eq!(app.read(|r| r.room_art().map(|a| a.key)), key("Alpha"));
    app.queue_is(&["Echo 1"], 0);
    app.plays(1, "Echo 1", true, 0);
    assert_eq!(app.read(|r| r.room_art().map(|a| a.key)), key("Echo"), "and follows it");
    let asked = app.read(|r| r.covers.queued().first().map(|c| c.key));
    assert_eq!(asked, key("Echo"), "which is asked for before all others");
    app.keys("f");
    assert_eq!(app.read(|r| r.room_art().map(|a| a.key)), key("Delta"));
}

#[gpui::test]
fn the_queue_opens_over_the_deck_and_gives_the_keyboard_back(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_twice();
    let front = app.front();
    let on_covers = app.read(|r| r.rail_focus.clone());
    app.focus(&on_covers);
    let close = popover_close(popover_layout(&frame(SMALL.0, SMALL.1), true, 2).panel);
    for way_out in ["q", "escape", "close", "outside"] {
        app.keys("q");
        assert_eq!((app.shown(), app.walked()), (OPEN, Some(2)), "on the song that plays");
        match way_out {
            "close" => app.click(middle(close)),
            // The record in front is under it, and a press on that would play it.
            "outside" => app.click((420.0, MIDDLE)),
            key => app.keys(key),
        }
        app.cx.run_until_parked();
        assert_eq!(app.shown(), NEITHER, "{way_out}");
        assert!(app.on_covers(), "{way_out}");
    }
    assert_eq!(app.sent(), [""; 0], "the press outside was not for the record");
    assert_eq!(app.front(), front);
    app.press_part(Part::Queue);
    assert_eq!(app.shown(), OPEN);
}

#[gpui::test]
fn q_goes_to_the_playing_song_when_the_queue_is_there_already(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_twice();
    app.keys("f");
    assert_eq!(app.walked(), None, "nothing is marked before a key asks for it");
    app.keys("q");
    assert_eq!((app.shown(), app.walked()), (LISTENING, Some(2)));
    app.keys("down down q");
    assert_eq!(app.walked(), Some(2));
    app.keys("f f down");
    assert_eq!(app.walked(), Some(2), "the first arrow lands there too");
    assert_eq!(app.tip(Part::Queue), "Focus queue");
    app.press_part(Part::Queue);
    assert_eq!((app.shown(), app.walked()), (LISTENING, Some(2)));
}

#[gpui::test]
fn a_press_is_about_its_own_occurrence_of_a_repeated_song(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_twice();
    for listening in [false, true] {
        app.keys(if listening { "f" } else { "q" });
        app.click(row(listening, 2, 2));
        assert_eq!(app.sent(), ["jump(queuekey(4))"], "the second of the two");
        app.click(row(listening, 1, 2));
        app.click(row(listening, 0, 2));
        assert_eq!(app.sent(), ["jump(queuekey(3))", "toggle"]);
        app.keys("home down down enter");
        assert_eq!(app.sent(), ["jump(queuekey(4))"]);
        app.keys("home enter space");
        assert_eq!(app.sent(), ["toggle", "toggle"]);
        app.keys("escape");
        assert_eq!(app.shown(), NEITHER);
    }
}

#[gpui::test]
fn removing_an_entry_moves_on_to_the_next(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.queue_is(&["Alpha 1", "Alpha 2", "Alpha 1", "Alpha 3", "Alpha 1"], 1);
    app.plays(2, "Alpha 2", true, 0);
    let _ = app.sent();
    for listening in [false, true] {
        app.keys(if listening { "f" } else { "q" });
        app.keys("home down delete");
        assert_eq!((app.sent(), app.walked()), (vec!["remove(queuekey(3))".into()], Some(4)));
        app.keys("end delete");
        assert_eq!((app.sent(), app.walked()), (vec!["remove(queuekey(5))".into()], Some(4)), "the last has only one before it");
        app.keys("home delete");
        assert_eq!((app.sent(), app.walked()), (vec![], Some(2)), "what plays stays");
        // The glyph, which is not a press on the row under it.
        app.click(remove(listening, 1, 3));
        assert_eq!((app.sent(), app.walked()), (vec!["remove(queuekey(3))".into()], Some(4)));
        app.keys("escape");
    }
}

#[gpui::test]
fn a_press_on_the_button_that_removes_is_not_one_on_its_row(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_twice();
    let elsewhere = app.read(|r| r.rail_focus.clone());
    for listening in [false, true] {
        app.keys(if listening { "f" } else { "q" });
        app.focus(&elsewhere);
        let (glyph, words) = (remove(listening, 1, 2), row(listening, 1, 2));
        app.press(glyph.0, glyph.1);
        assert_eq!(app.walked(), Some(2), "a press anywhere in the list gives it the keyboard");
        app.drag(words.0, words.1);
        app.release(words.0, words.1);
        assert_eq!(app.sent(), Vec::<String>::new(), "it was let go beside the button");
        // Nothing is left of it.
        app.release(words.0, words.1);
        app.click(words);
        assert_eq!(app.sent(), ["jump(queuekey(3))"]);
        app.keys("escape");
    }
}

#[gpui::test]
fn a_finger_where_the_button_would_be_plays_the_entry(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_twice();
    for listening in [false, true] {
        app.keys(if listening { "f" } else { "q" });
        app.finger(remove(listening, 1, 2));
        assert_eq!(app.sent(), ["jump(queuekey(3))"], "it has not seen a button there");
        app.click(remove(listening, 1, 2));
        assert_eq!(app.sent(), ["remove(queuekey(3))"], "the mouse has");
        app.keys("escape");
    }
}

#[gpui::test]
fn the_keyboard_goes_to_a_neighbour_of_an_entry_that_went_away(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.queue_is(&["Alpha 1", "Alpha 2", "Alpha 3", "Bravo 1"], 0);
    app.plays(1, "Alpha 1", true, 0);
    app.keys("f q down down");
    assert_eq!(app.walked(), Some(3));
    // The next song plays: the entry stays, one row further up.
    app.queue_is(&["Alpha 1", "Alpha 2", "Alpha 3", "Bravo 1"], 1);
    assert_eq!(app.walked(), Some(3));
    // Another queue, with keys of its own: the same row.
    app.queue_is(&["Charlie 1", "Charlie 2"], 0);
    assert_eq!(app.walked(), Some(2));
    app.keys("up");
    assert_eq!(app.walked(), Some(1));
}

#[gpui::test]
fn the_keys_bring_the_rows_they_walk_to_into_view(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    let titles: Vec<String> = (0..60).map(|i| format!("{} {}", TITLES[i / 3 % 9], i % 3 + 1)).collect();
    app.queue_is(&titles.iter().map(String::as_str).collect::<Vec<_>>(), 0);
    app.plays(1, "Alpha 1", true, 0);
    let list = popover_layout(&frame(SMALL.0, SMALL.1), true, 59).queue.list;
    app.keys("q end");
    app.rest();
    assert_eq!(app.walked(), Some(60));
    assert_eq!(app.read(|r| r.queue.scroll.below()), 0.0);
    app.keys("home");
    app.rest();
    assert_eq!((app.walked(), app.read(|r| r.queue.scroll.pos())), (Some(1), 0.0));
    app.keys("pagedown");
    app.rest();
    let (key, pos) = (app.walked().unwrap(), app.read(|r| r.queue.scroll.pos()));
    assert!(key > 3, "a page is more than a song: {key}");
    let top = (key as f32 - 2.0) * 56.0 - pos;
    assert!(top >= 0.0 && top + 56.0 <= list.h, "{top} of {}", list.h);
}

#[gpui::test]
fn a_song_that_ends_leaves_the_rows_in_view_where_they_are(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    let titles: Vec<String> = (0..60).map(|i| format!("{} {}", TITLES[i / 3 % 9], i % 3 + 1)).collect();
    let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
    app.queue_is(&titles, 0);
    app.plays(1, "Alpha 1", true, 0);
    app.keys("f");
    let lane = stage_layout(&frame(SMALL.0, SMALL.1), true).queue.list;
    app.scroll(lane.y + 100.0, ScrollDelta::Pixels(point(px(0.0), px(-600.0))), Modifiers::default());
    app.rest();
    assert_eq!(app.read(|r| r.queue.scroll.pos()), 600.0);
    app.queue_is(&titles, 1);
    app.plays(2, "Alpha 2", true, 0);
    assert_eq!(app.read(|r| r.queue.scroll.pos()), 544.0, "one row less above them");
    // At its top the list stays at its top.
    app.keys("q");
    app.root.update(app.cx, |r, _| r.queue.scroll.reset());
    app.queue_is(&titles, 2);
    assert_eq!(app.read(|r| r.queue.scroll.pos()), 0.0);
}

#[gpui::test]
fn the_volume_is_in_the_queue_where_the_deck_has_no_room_for_it(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_twice();
    assert!(app.read(|r| r.player.rect(Part::Volume)).is_none());
    for key in ["q", "f"] {
        app.keys(key);
        let rail = app.read(|r| r.player.rect(Part::Volume)).expect("a rail");
        let (from, to) = (on(rail, 0.25), on(rail, 0.5));
        app.press(from.0, from.1);
        // It is still held after the frames in between.
        app.frame();
        app.drag(to.0, to.1);
        app.frame();
        app.release(to.0, to.1);
        assert_eq!(app.sent(), ["volume 0.25", "volume 0.50"]);
        app.press_part(Part::Speaker);
        app.press_part(Part::Speaker);
        assert_eq!(app.sent(), ["setmuted(true)", "setmuted(false)"]);
        assert_ne!(app.shown(), NEITHER, "a press in the queue does not close it");
        app.keys("escape");
        assert!(app.read(|r| r.player.rect(Part::Volume)).is_none());
    }
    app.resize(1600.0, 1000.0);
    let deck = app.read(|r| r.player.rect(Part::Volume)).expect("the deck's own");
    app.keys("f");
    assert_eq!(app.read(|r| r.player.rect(Part::Volume)), Some(deck));
}

#[gpui::test]
fn tab_stays_inside_the_open_queue(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_twice();
    app.keys("q");
    let stops = |r: &PhlowRoot| {
        [r.handle(Tip::Deck(Part::Speaker)), r.handle(Tip::Deck(Part::Volume)), r.handle(Tip::CloseQueue), r.queue.focus.clone()]
    };
    let stops = app.read(stops);
    for (forth, back) in [(true, false), (false, true)] {
        let mut order: Vec<_> = stops.iter().collect();
        if back {
            order = vec![&stops[2], &stops[1], &stops[0], &stops[3]];
        }
        for stop in order {
            app.cx.update(|window, cx| {
                let action: Box<dyn gpui::Action> = if forth { Box::new(super::super::FocusNext) } else { Box::new(super::super::FocusPrev) };
                window.dispatch_action(action, cx);
            });
            app.cx.run_until_parked();
            assert!(app.cx.update(|window, _| stop.is_focused(window)), "forth: {forth}");
        }
    }
    // The button of the sheet closes it with a key too.
    let close = stops[2].clone();
    app.focus(&close);
    app.tap("enter");
    assert_eq!(app.shown(), NEITHER);
    assert_eq!(app.sent(), [""; 0]);
}

#[gpui::test]
fn the_deck_keeps_its_keys_while_the_queue_is_open(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_twice();
    let target = app.read(|r| r.browse.album_target);
    app.keys("q space shift-right m");
    assert_eq!(app.sent(), ["toggle", "next", "setmuted(true)"]);
    app.keys("2 f right a");
    assert_eq!((app.shown(), app.read(|r| r.browse.album_target)), (OPEN, target), "the rest waits");
}

#[gpui::test]
fn a_long_queue_sets_only_the_rows_that_show(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    let titles: Vec<&str> = (0..10_000).map(|i| ["Alpha 1", "Bravo 2", "Charlie 3"][i % 3]).collect();
    app.queue_is(&titles, 0);
    app.plays(1, "Alpha 1", true, 0);
    app.keys("f");
    app.frame();
    assert!(app.read(|r| r.queue.set_rows()) < 20);
    // The last of them are whole, however far down.
    app.keys("down end");
    app.rest();
    assert_eq!(app.walked(), Some(10_000));
    let (pos, below) = app.read(|r| (r.queue.scroll.exact(), r.queue.scroll.below()));
    let list = stage_layout(&frame(SMALL.0, SMALL.1), true).queue.list;
    assert_eq!((pos, below), (9_999.0 * 56.0 - f64::from(list.h), 0.0));
}

#[gpui::test]
fn the_hints_of_a_row_say_what_a_press_does(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_twice();
    app.keys("q");
    let say = |app: &mut App, tip: Tip| app.read(|r| r.tip_text(tip)).map(|t| t.to_string());
    assert_eq!(say(&mut app, Tip::Queued(QueueKey(2))).as_deref(), Some("Pause"));
    assert_eq!(say(&mut app, Tip::Queued(QueueKey(3))).as_deref(), Some("Play Alpha 1"));
    assert_eq!(say(&mut app, Tip::Unqueue(QueueKey(3))).as_deref(), Some("Remove Alpha 1 from queue"));
    assert_eq!(say(&mut app, Tip::Queued(QueueKey(1))), None, "it has passed");
    app.plays(2, "Alpha 2", false, 0);
    assert_eq!(say(&mut app, Tip::Queued(QueueKey(2))).as_deref(), Some("Play"));
    // Over the glyph, and back over the rest of its row.
    let (glyph, words) = (remove(false, 1, 2), row(false, 1, 2));
    for (at, hint) in [(words, "Play Alpha 1"), (glyph, "Remove Alpha 1 from queue"), (words, "Play Alpha 1")] {
        app.cx.simulate_mouse_move(point(px(at.0), px(at.1)), None, Modifiers::default());
        std::thread::sleep(Duration::from_millis(370));
        app.frame();
        assert_eq!(app.hint().as_deref(), Some(hint));
    }
}

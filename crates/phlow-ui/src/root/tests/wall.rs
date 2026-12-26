//! The wall over the Songs table in a test window: what it leaves alone while the
//! experiment is off, dragging and labels, the way back, and the keyboard.

use super::songs::many;
use super::*;
use std::ops::Range;
use crate::root::Experiment;
use crate::root::wall::{WallPart, worth_a_bake};
use crate::state::View;
use phlow_audio::AudioCmd;

impl App<'_> {
    fn wall(&mut self, on: bool) {
        let next = if on { Experiments::with([Experiment::Songs]) } else { Experiments::default() };
        let root = self.root.clone();
        self.cx.update(|window, cx| root.update(cx, |r, cx| r.set_experiments(next, window, cx)));
        self.cx.run_until_parked();
        self.frame();
    }

    fn part_rect(&mut self, part: WallPart) -> Option<Rect> {
        self.read(|r| r.wall_rect(part, &frame(r.last_size.0, r.last_size.1)))
    }

    fn use_part(&mut self, part: WallPart) {
        let at = middle(self.part_rect(part).expect("it shows"));
        self.click(at);
        self.cx.run_until_parked();
        self.frame();
    }

    fn rows(&mut self) -> usize {
        self.read(|r| r.browse.songs.table().unwrap().len())
    }

    /// Drags over the covers, from one part of their width to another.
    fn sweep(&mut self, from: f32, to: f32) -> (f32, f32) {
        let art = self.part_rect(WallPart::Covers).unwrap();
        let y = art.y + 8.0;
        self.press(art.x + art.w * from, y);
        self.drag(art.x + art.w * to, y);
        (art.x + art.w * to, y)
    }

    fn wall_labels(&mut self) -> (String, String) {
        self.read(|r| r.wall_words(r.browse.songs.table().unwrap(), None))
    }

    /// Answers with a small picture for as long as the wall asks for covers.
    /// Returns in how many batches it did.
    fn answer_covers(&mut self) -> usize {
        let image = Arc::new(image::RgbaImage::from_pixel(64, 64, image::Rgba([9, 9, 9, 255])));
        for batches in 0.. {
            let asked = self.read(|r| r.wall_covers().to_vec());
            if asked.is_empty() {
                return batches;
            }
            self.root.update(self.cx, |r, cx| {
                for request in &asked {
                    r.cover_arrived(request.key, request.size, image.clone(), cx);
                }
            });
            self.cx.run_until_parked();
            self.frame();
        }
        unreachable!()
    }

    fn kept(&mut self) -> usize {
        self.read(|r| r.browse.songs.kept().len())
    }
}

/// A window on sixty records with the wall over their songs.
fn walled(cx: &mut TestAppContext) -> App<'_> {
    let mut app = open(cx, many(60, 1));
    app.wall(true);
    app.tap("3");
    app.tap("home");
    app.frame();
    app
}

#[gpui::test]
fn without_the_experiment_the_table_is_as_it_was(cx: &mut TestAppContext) {
    let mut app = open(cx, many(60, 1));
    app.tap("3");
    app.frame();
    let panel = |app: &mut App<'_>| {
        app.read(|r| {
            let f = frame(r.last_size.0, r.last_size.1);
            (r.sheet_in(&f).panel, crate::songs::Sheet::new(&f).panel)
        })
    };
    let (now, plain) = panel(&mut app);
    assert_eq!(now, plain);
    assert!(app.cx.debug_bounds("wall-covers").is_none());
    app.wall(true);
    assert!(app.cx.debug_bounds("wall-covers").is_some());
    let (now, plain) = panel(&mut app);
    assert!(now.y > plain.y && now.h > 300.0, "the table stays: {now:?}");
    app.wall(false);
    let (now, plain) = panel(&mut app);
    assert_eq!(now, plain);
    assert!(app.cx.debug_bounds("wall-covers").is_none());
}

#[gpui::test]
fn a_drag_counts_and_keeps_and_esc_goes_back_to_the_same_place(cx: &mut TestAppContext) {
    let mut app = walled(cx);
    app.cx.simulate_keystrokes("pagedown pagedown pagedown");
    // Take the reference position only after the last Page Down has settled.
    app.still();
    let before = app.read(|r| (r.songs.scroll.exact(), r.browse.songs.selected));
    assert!(before.0 > 0.0);
    let (x, y) = app.sweep(0.0, 0.25);
    app.frame();
    let (count, name) = app.wall_labels();
    let held = app.read(|r| r.wall.sweep.unwrap().range().len());
    assert_eq!(count, format!("{held} songs"), "it says how many before the button comes up");
    assert_eq!(name, format!("Z01 – Z{}", held.div_ceil(3)));
    assert_eq!(app.rows(), 180, "and nothing is left out yet");
    app.release(x, y);
    app.cx.run_until_parked();
    app.frame();
    assert_eq!((app.rows(), app.kept()), (held, 1));
    assert_eq!(app.wall_labels(), (name, format!("{held} of 180 songs")));
    app.tap("escape");
    app.frame();
    assert_eq!((app.view(), app.rows()), (View::Songs, 180));
    assert_eq!(app.read(|r| (r.songs.scroll.exact(), r.browse.songs.selected)), before);
    app.tap("escape");
    assert_eq!(app.view(), View::Albums { scope: None });
}

#[gpui::test]
fn esc_lets_go_of_a_drag_and_keeps_nothing(cx: &mut TestAppContext) {
    let mut app = walled(cx);
    let (x, y) = app.sweep(0.1, 0.5);
    app.tap("escape");
    app.release(x, y);
    app.cx.run_until_parked();
    assert_eq!((app.rows(), app.view()), (180, View::Songs));
}

#[gpui::test]
fn a_click_on_the_covers_takes_the_table_there_and_plays_nothing(cx: &mut TestAppContext) {
    let mut app = walled(cx);
    app.read(|r| r.sent.borrow_mut().clear());
    let art = app.part_rect(WallPart::Covers).unwrap();
    let at = (art.x + art.w * 0.7, art.y + 8.0);
    let row = app.read(|r| r.wall_here().unwrap().row(at.0, at.1, false)).unwrap();
    app.click(at);
    app.cx.run_until_parked();
    assert_eq!(app.read(|r| r.browse.songs.selected_row()), Some(row));
    assert_eq!((app.rows(), app.kept()), (180, 0));
    assert!(app.read(|r| r.sent.borrow().iter().all(|c| !matches!(c, AudioCmd::Replace { .. }))));
}

#[gpui::test]
fn what_plays_is_what_was_kept(cx: &mut TestAppContext) {
    let mut app = walled(cx);
    app.tap("end");
    let (x, y) = app.sweep(0.0, 0.2);
    app.release(x, y);
    app.cx.run_until_parked();
    let n = app.rows();
    app.read(|r| r.sent.borrow_mut().clear());
    assert_eq!(app.read(|r| r.browse.songs.selected_row()), Some(0));
    app.tap("enter");
    let queued = app.read(|r| {
        r.sent.borrow().iter().find_map(|c| match c {
            AudioCmd::Replace { items, .. } => Some(items.len()),
            _ => None,
        })
    });
    assert_eq!(queued, Some(n));
}

#[gpui::test]
fn the_keyboard_keeps_a_part_of_the_covers(cx: &mut TestAppContext) {
    let records: Vec<(String, String)> =
        (0..30).map(|i| (format!("R{i}"), format!("{}rtist", ["A", "B", "C"][i % 3]))).collect();
    let all: Vec<_> = records.iter().map(|(t, a)| (t.as_str(), a.as_str(), 3, Some(1990))).collect();
    let mut app = open(cx, dated(&all, 1));
    app.wall(true);
    app.tap("3");
    let covers = app.read(|r| r.handle(Tip::Wall(WallPart::Covers)));
    app.focus(&covers);
    app.cx.simulate_keystrokes("home right enter");
    app.cx.run_until_parked();
    app.frame();
    assert_eq!((app.rows(), app.kept()), (30, 1));
    assert_eq!(app.wall_labels().0, "B");
    assert!(app.cx.update(|window, _| covers.is_focused(window)));
    // The button that leads back goes with the last step, and the songs have the keyboard then.
    let back = app.read(|r| r.handle(Tip::Wall(WallPart::Back)));
    app.focus(&back);
    app.tap("enter");
    app.frame();
    assert_eq!(app.rows(), 90);
    assert!(app.part_rect(WallPart::Back).is_none());
    let songs = app.read(|r| r.songs.focus.clone());
    assert!(app.cx.update(|window, _| songs.is_focused(window)));
}

#[gpui::test]
fn the_wall_opens_with_labels_and_a_label_keeps_its_part(cx: &mut TestAppContext) {
    let mut app = open(cx, many(60, 1));
    app.wall(true);
    app.tap("3");
    let strip = app.part_rect(WallPart::Covers).unwrap();
    app.use_part(WallPart::Size);
    let open = app.part_rect(WallPart::Covers).unwrap();
    assert!(open.h > 2.0 * strip.h);
    app.root.update(app.cx, |r, cx| r.sort_by(phlow_library::Column::Year, false, cx));
    app.cx.run_until_parked();
    app.frame();
    let (x, y) = app.read(|r| {
        let place = r.wall_place(&frame(r.last_size.0, r.last_size.1)).unwrap().labels.unwrap();
        (place.x + 4.0, place.y + 14.0)
    });
    // All of these years are of one decade, so the years are the parts.
    app.click((x, y));
    app.cx.run_until_parked();
    app.frame();
    assert_eq!(app.wall_labels().0, "1970");
    assert_eq!(app.rows(), 27);
    app.use_part(WallPart::Back);
    assert_eq!(app.rows(), 180);
}

#[gpui::test]
fn turning_it_off_shows_every_song_where_the_table_was(cx: &mut TestAppContext) {
    let mut app = walled(cx);
    app.root.update(app.cx, |r, cx| r.sort_by(phlow_library::Column::Title, false, cx));
    app.cx.run_until_parked();
    app.root.update(app.cx, |r, _| r.songs.scroll.place(900.0));
    app.frame();
    let first = app.read(|r| r.browse.songs.first);
    app.use_part(WallPart::Colour);
    assert!(app.read(|r| r.browse.songs.by_colour()));
    app.use_part(WallPart::Colour);
    app.root.update(app.cx, |r, _| r.songs.scroll.place(900.0));
    app.frame();
    let (x, y) = app.sweep(0.1, 0.3);
    app.release(x, y);
    app.cx.run_until_parked();
    assert!(app.rows() < 180);
    app.wall(false);
    app.frame();
    assert_eq!(app.rows(), 180);
    assert_eq!(
        app.read(|r| (r.browse.songs.keys[0].column, r.browse.songs.first)),
        (phlow_library::Column::Title, first)
    );
    assert!(app.read(|r| r.wall.picture.is_none() && r.wall.tiles.is_empty()));
}

#[gpui::test]
fn a_library_without_what_was_kept_shows_all_of_it(cx: &mut TestAppContext) {
    let mut app = walled(cx);
    let (x, y) = app.sweep(0.0, 0.1);
    app.release(x, y);
    app.cx.run_until_parked();
    app.adopt(records(&[("Other", "Somebody", 5)], 2));
    app.frame();
    assert_eq!((app.rows(), app.kept()), (5, 0));
}

#[gpui::test]
fn many_covers_take_few_bakes_and_all_come_onto_the_picture(cx: &mut TestAppContext) {
    // Two thousand records in batches of 96, on a computer that is never late.
    let (mut fresh, mut bakes) = (0, 0);
    for there in (96..2000).step_by(96) {
        fresh += 96;
        if worth_a_bake(fresh, there, Some(Duration::from_millis(100))) {
            (fresh, bakes) = (0, bakes + 1);
        }
    }
    assert_eq!(bakes, 5, "and one for the last of them");
    assert!(worth_a_bake(96, 1920, Some(Duration::from_secs(1))), "a slow one shows what it has");
    assert!(!worth_a_bake(0, 0, None) && !worth_a_bake(0, 96, Some(Duration::from_secs(9))));

    let titles: Vec<&str> = (0..300).map(|n| &*format!("Record {n:03}").leak()).collect();
    let mut app = open(cx, library(&titles, 1, |t| Some(CoverKey(t[7..].parse::<u128>().unwrap() + 1))));
    app.wall(true);
    app.tap("3");
    app.frame();
    let batches = app.answer_covers();
    app.cx.run_until_parked();
    app.frame();
    assert_eq!((batches, app.read(|r| r.wall.tiles.len())), (4, 300));
    let (rev, picture) = app.read(|r| (r.wall.tiles_rev, r.wall.picture.as_ref().map(|p| p.key.1)));
    assert_eq!(picture, Some(rev), "the last of them are on it");
}

#[gpui::test]
fn covers_are_asked_for_once_and_the_picture_is_baked_when_they_are_there(cx: &mut TestAppContext) {
    let mut app =
        open(cx, library(&TITLES, 1, |t| Some(CoverKey(t.len() as u128 * 100 + u128::from(t.as_bytes()[0])))));
    app.wall(true);
    app.tap("3");
    app.frame();
    let asked = app.read(|r| r.wall_covers().to_vec());
    assert_eq!(asked.len(), TITLES.len());
    let rev = app.read(|r| r.wall.tiles_rev);
    let image = Arc::new(image::RgbaImage::from_pixel(64, 64, image::Rgba([9, 9, 9, 255])));
    app.root.update(app.cx, |r, cx| {
        for request in &asked[1..] {
            r.cover_arrived(request.key, request.size, image.clone(), cx);
        }
        assert_eq!(r.wall.tiles_rev, rev, "not for each of them");
        r.cover_failed(asked[0].key, asked[0].size, cx);
    });
    app.cx.run_until_parked();
    for _ in 0..3 {
        app.frame();
    }
    assert_eq!(app.read(|r| (r.wall.tiles.len(), r.wall_covers().len())), (TITLES.len() - 1, 0));
    assert_eq!(app.read(|r| r.wall.picture.as_ref().map(|p| p.key.1)), Some(rev + 1));
    // At rest it asks for no frame.
    std::thread::sleep(Duration::from_millis(200));
    app.frame();
    assert!(app.read(|r| r.wall_settled()));
}

/// A window on 1,200 songs, where one is less than a pixel wide on the strip.
fn narrow(cx: &mut TestAppContext) -> App<'_> {
    let mut app = open(cx, many(400, 1));
    app.wall(true);
    app.tap("3");
    app.tap("home");
    app.frame();
    app
}

impl App<'_> {
    /// The pointer moves over the strip, `x` from its left end.
    fn point_strip(&mut self, x: f32) {
        let art = self.part_rect(WallPart::Covers).unwrap();
        self.cx.simulate_mouse_move(point(px(art.x + x), px(art.y + 20.0)), None, Modifiers::default());
        self.frame();
    }

    fn lens(&mut self) -> Option<crate::wall::Lens> {
        self.read(|r| r.wall.glass.open().copied())
    }

    /// Lets the lens finish its way.
    fn wait_lens(&mut self) {
        std::thread::sleep(Duration::from_millis(150));
        self.frame();
    }
}

#[gpui::test]
fn a_click_in_the_lens_goes_to_the_song_that_is_lit(cx: &mut TestAppContext) {
    let mut app = narrow(cx);
    assert!(app.lens().is_none());
    app.point_strip(300.0);
    let lens = app.lens().expect("it opens under the pointer");
    assert_eq!(lens.centre, 300.0);
    // To the next record and no farther: these have three songs each.
    let row = app.read(|r| r.wall.glass.lit().unwrap().start);
    app.point_strip(300.0 + 3.0 * lens.fine);
    assert_eq!(app.lens(), Some(lens), "the hand is fine in it");
    let lit = app.read(|r| r.wall.glass.lit()).unwrap();
    assert_eq!(lit, row + 3..row + 6);
    let title = app.wall_labels().0;
    let art = app.part_rect(WallPart::Covers).unwrap();
    app.click((art.x + 300.0 + 3.0 * lens.fine, art.y + 20.0));
    app.cx.run_until_parked();
    let chosen = app.read(|r| r.browse.songs.selected_row()).unwrap();
    assert!(lit.contains(&chosen));
    assert_eq!(app.read(|r| r.browse.songs.table().unwrap().song(chosen).title.to_string()), title);
    assert_eq!((app.rows(), app.kept()), (1200, 0));
    // It goes when the pointer does, and then the window rests.
    app.cx.simulate_mouse_move(point(px(art.x + 300.0), px(art.y + 400.0)), None, Modifiers::default());
    assert!(app.lens().is_none());
    app.wait_lens();
    assert!(app.read(|r| r.wall.glass.lit().is_none()));
}

#[gpui::test]
fn a_drag_in_the_lens_keeps_what_the_head_line_says(cx: &mut TestAppContext) {
    let mut app = narrow(cx);
    app.point_strip(300.0);
    let lens = app.lens().unwrap();
    let art = app.part_rect(WallPart::Covers).unwrap();
    let first = app.read(|r| r.wall.glass.lit().unwrap().start);
    // A little after its edge.
    let from = lens.place(first as f32) + 3.0;
    app.press(art.x + from, art.y + 20.0);
    // Over the edge of the lens and along the strip, and out of it below.
    for x in 0..200 {
        app.drag(art.x + from + x as f32, art.y + 20.0 + x as f32);
    }
    app.frame();
    assert!(app.lens().unwrap().centre > 300.0, "it comes along, and stays while it is held");
    let range = app.read(|r| r.wall.sweep.unwrap().range());
    assert_eq!(range.start, first, "it begins with the record");
    assert!(range.len() as f32 > 200.0 / lens.fine, "{range:?}");
    let (count, name) = app.wall_labels();
    assert_eq!(count, format!("{} songs", range.len()));
    let titles = |app: &mut App<'_>, rows: Range<usize>| {
        app.read(|r| rows.map(|row| r.browse.songs.table().unwrap().song(row).title.to_string()).collect::<Vec<_>>())
    };
    let meant = titles(&mut app, range.clone());
    app.release(art.x + from + 199.0, art.y + 219.0);
    assert!(app.lens().is_none(), "the pointer is not on the strip any more");
    app.cx.run_until_parked();
    app.frame();
    assert_eq!((app.rows(), app.kept()), (range.len(), 1));
    assert_eq!(titles(&mut app, 0..range.len()), meant);
    assert_eq!(app.wall_labels().0, name);
}

#[gpui::test]
fn a_drag_in_the_lens_can_be_let_go(cx: &mut TestAppContext) {
    let mut app = narrow(cx);
    let art = app.part_rect(WallPart::Covers).unwrap();
    for by_key in [true, false] {
        app.point_strip(300.0);
        app.press(art.x + 300.0, art.y + 20.0);
        app.drag(art.x + 360.0, art.y + 20.0);
        assert!(app.read(|r| r.wall.sweep.is_some_and(|s| s.range().len() > 1)));
        if by_key {
            app.tap("escape");
        } else {
            // The button came up over another window.
            app.point_strip(340.0);
        }
        assert!(app.read(|r| r.wall.sweep.is_none()));
        app.release(art.x + 360.0, art.y + 20.0);
        app.cx.run_until_parked();
        assert_eq!((app.rows(), app.view()), (1200, View::Songs));
    }
}

#[gpui::test]
fn a_record_of_one_song_can_be_pointed_at(cx: &mut TestAppContext) {
    // Its place in the lens is narrower than the mark of a song.
    let titles: Vec<String> = (0..240).map(|i| format!("R{i:03}")).collect();
    let all: Vec<_> =
        titles.iter().enumerate().map(|(i, t)| (t.as_str(), "Artist", if i % 2 == 0 { 1 } else { 25 }, Some(1990))).collect();
    let mut app = open(cx, dated(&all, 1));
    app.wall(true);
    app.tap("3");
    app.frame();
    app.point_strip(1.0);
    assert!(app.lens().unwrap().fine < 5.0);
    let mut alone = 0;
    for x in 1..500 {
        app.point_strip(x as f32 * 0.7);
        alone += usize::from(app.read(|r| r.wall.glass.lit().unwrap().len()) == 1);
    }
    assert!(alone > 0, "none was met");
}

#[gpui::test]
fn another_table_or_another_view_closes_the_lens(cx: &mut TestAppContext) {
    let mut app = narrow(cx);
    app.point_strip(300.0);
    app.root.update(app.cx, |r, cx| r.sort_by(phlow_library::Column::Title, false, cx));
    app.cx.run_until_parked();
    app.frame();
    assert!(app.lens().is_none());
    app.point_strip(301.0);
    assert!(app.lens().is_some());
    app.tap("1");
    app.frame();
    assert!(app.lens().is_none());
    // The covers in full have no need of it.
    app.tap("3");
    app.frame();
    app.point_strip(302.0);
    app.use_part(WallPart::Size);
    app.point_strip(303.0);
    assert!(app.lens().is_none());
}

#[gpui::test]
fn wide_songs_have_no_lens_and_with_reduced_motion_it_is_there_at_once(cx: &mut TestAppContext) {
    let mut app = walled(cx);
    app.point_strip(300.0);
    assert!(app.lens().is_none());
    app.close();
    let mut app = open_with(cx, many(400, 1), MotionPref::Reduced);
    app.wall(true);
    app.tap("3");
    app.frame();
    app.point_strip(300.0);
    assert!(app.lens().is_some());
    assert!(!app.root.update(app.cx, |r, _| r.advance_wall(Instant::now())), "no frames for it");
    app.root.update(app.cx, |r, cx| r.wall_key(crate::state::KeyPress::new(crate::state::Key::Right), cx));
    app.frame();
    assert!(app.read(|r| r.wall.glass.lit().is_none()), "the arrows go without it");
}

/// How long a frame takes to build while the pointer goes along the strip.
#[gpui::test]
#[ignore = "timing: run with --release -- --ignored --nocapture"]
fn time_the_pointer_over_the_strip(cx: &mut TestAppContext) {
    let titles: Vec<&str> = (0..1067).map(|n| &*format!("Record {n:04}").leak()).collect();
    let mut app = open(cx, library(&titles, 1, |t| Some(CoverKey(t[7..].parse::<u128>().unwrap() + 1))));
    app.wall(true);
    app.tap("3");
    app.frame();
    app.answer_covers();
    let art = app.part_rect(WallPart::Covers).unwrap();
    let mut took = Vec::new();
    for step in 0..2000 {
        let along = step % 1000;
        let x = art.x + art.w * if step < 1000 { along } else { 1000 - along } as f32 / 1000.0;
        app.cx.simulate_mouse_move(point(px(x), px(art.y + 10.0)), None, Modifiers::default());
        let since = Instant::now();
        app.cx.update(|window, cx| {
            window.refresh();
            window.simulate_next_frame(cx);
        });
        took.push(since.elapsed());
        app.cx.run_until_parked();
    }
    took.sort_unstable();
    println!("a frame over {} songs: {:?} in the middle, {:?} at 95%, {:?} at 99%", app.rows(), took[1000], took[1900], took[1980]);
}

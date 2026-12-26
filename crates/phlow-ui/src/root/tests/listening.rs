//! The immersive listening view in a window: what plays, what only looks, and
//! what goes when nobody is there.

use super::super::player::Part;
use super::*;
use crate::experiments::{Experiment, ListeningStyle};
use crate::groove::{self, PARTS, Timeline};
use crate::state::View;

const WIDE: (f32, f32) = (1600.0, 1000.0);

#[gpui::test]
fn artwork_shortcuts_control_the_player_and_work_from_help(cx: &mut TestAppContext) {
    TRIED.set(Experiments::parse("help,overtones").unwrap());
    let mut app = open_with(cx, records(&[("Alpha", "Tester", 3)], 1), MotionPref::Reduced);
    app.plays_album("Alpha");
    app.plays(2, "Alpha 2", false, 10_000);
    app.keys("f");
    for overtones in [true, false] {
        assert_eq!(app.read(|r| r.overtones_on()), overtones);
        app.keys("up down");
        assert_eq!(app.sent(), ["volume 0.69", "volume 0.68"]);
        app.keys("home right pageup");
        // The player coalesces rapid seeks before sending them to the engine.
        assert_eq!(app.read(|r| r.player.position(Instant::now())), Some(35_000));
        app.wait(100);
        assert_eq!(app.sent().last().unwrap(), "seek 2 35000");
        app.keys("?");
        assert!(app.read(|r| r.browse.help_open));
        app.keys("v");
        assert!(app.read(|r| !r.browse.help_open && r.line_by_line_on() == overtones));
        assert!(app.sent().is_empty());
    }
    // The Sleeve has it too, from the sheet as well.
    app.turns_to(ListeningStyle::Sleeve);
    app.keys("? v");
    assert!(app.read(|r| !r.browse.help_open && r.overtones_on()));
}

#[gpui::test]
fn overtones_seeks_on_release_and_lets_a_sheet_or_escape_cancel(cx: &mut TestAppContext) {
    TRIED.set(Experiments::parse("playbar,overtones").unwrap());
    let mut app = open_with(cx, records(&[("Alpha", "Tester", 3)], 1), MotionPref::Reduced);
    app.resize(1440.0, 900.0);
    app.plays_album("Alpha");
    app.keys("f");
    app.click((720.0, 320.0));
    app.cx.run_until_parked();
    assert_eq!(app.sent(), ["toggle"]);
    for stop in ["escape", "q", "v", "release"] {
        app.press(720.0, 320.0);
        app.drag(850.0, 320.0);
        app.frame();
        assert!(app.read(|r| r.holding_overtones()));
        assert!(app.sent().is_empty());
        if stop != "release" {
            app.keys(stop);
        }
        app.release(850.0, 320.0);
        app.cx.run_until_parked();
        assert!(app.read(|r| r.listening() && !r.holding_overtones()));
        let sent = app.sent();
        if stop == "release" {
            assert!(matches!(&sent[..], [seek] if seek.starts_with("seek 2 ")), "{sent:?}");
        } else {
            assert!(sent.is_empty(), "{stop} left {sent:?}");
            match stop {
                "q" => app.keys("q"),
                // Round to the one it came from.
                "v" => (1..ListeningStyle::ALL.len()).for_each(|_| app.keys("v")),
                _ => {}
            }
        }
    }
}

#[gpui::test]
fn switching_artwork_keeps_the_song_and_uses_the_same_deck(cx: &mut TestAppContext) {
    TRIED.set(Experiments::parse("playbar,controls,overtones").unwrap());
    let mut app = open_with(cx, records(&[("Alpha", "Tester", 3)], 1), MotionPref::Reduced);
    app.plays_album("Alpha");
    let deck = app.middle_of(Part::Play);
    let playing = app.read(|r| r.player.key());
    let _ = app.sent();
    app.keys("f");
    for overtones in [true, false] {
        // On a busy machine the first picture takes longer than the view waits to rest.
        app.root.update(app.cx, |r, cx| r.stir(cx));
        app.frame();
        assert!(app.read(|r| r.overtones_on() == overtones && r.line_by_line_on() != overtones));
        assert!(app.read(|r| r.queue_place().is_none() && r.listening_interactive()));
        assert_eq!(app.middle_of(Part::Play), deck);
        app.leave_alone();
        assert!(app.rests());
        assert!(!app.read(|r| r.player.ticking()), "the faded player leaves timing to the artwork");
        app.plays(2, "Alpha 2", true, 12_000);
        assert!(app.rests());
        app.point(if overtones { (20.0, 10.0) } else { (24.0, 20.0) });
        assert!(!app.rests());
        assert!(app.read(|r| r.player.ticking()), "waking restores the playhead timer");
        assert!(app.read(|r| r.player.position(Instant::now()).unwrap() >= 12_000));
        app.keys("q");
        assert!(app.read(|r| r.browse.queue_open && !r.listening_interactive()));
        app.keys("escape f8 v");
        assert_eq!(app.read(|r| r.player.key()), playing);
    }
    // The Sleeve is one of them, and after the last comes the first.
    app.turns_to(ListeningStyle::Sleeve);
    app.keys("v");
    assert_eq!(app.read(|r| (r.listening_style(), r.player.key())), (ListeningStyle::Overtones, playing));
    app.keys("f9");
    assert!(app.read(|r| r.listening() && !r.immersive()));
    app.keys("f9");
    assert!(app.read(|r| r.overtones_on()));
    app.keys("escape");
    assert!(!app.read(|r| r.listening()));
    assert_eq!(app.sent(), Vec::<String>::new());
}

fn tried(cx: &mut TestAppContext, motion: MotionPref) -> App<'_> {
    TRIED.set(Experiments::with([Experiment::Listening]));
    let app = open_with(cx, records(&[("Alpha", "Tester", 3), ("Bravo", "Tester", 3)], 1), motion);
    TRIED.set(Experiments::none());
    app
}

impl App<'_> {
    /// Alpha 2 plays in its album, in a listening view with its sleeve cut.
    fn listens(&mut self) {
        self.plays_album("Alpha");
        self.keys("f");
        assert!(self.read(|r| r.immersive.state().2), "start with the sleeve visible");
        self.keys("g");
        self.cut();
    }

    fn cut(&mut self) {
        // The window was just given its size: the timer that waits for that to
        // settle is on the clock of the tests.
        let until = Instant::now() + Duration::from_secs(60);
        while Instant::now() < until {
            self.frame();
            if self.read(|r| r.immersive.state().0) {
                // On a busy machine that took longer than the view waits to rest.
                self.root.update(self.cx, |r, cx| r.stir(cx));
                return self.frame();
            }
            std::thread::sleep(Duration::from_millis(5));
            self.cx.executor().advance_clock(Duration::from_millis(5));
        }
        panic!("the sleeve was never cut");
    }

    fn art(&mut self) -> Rect {
        let (w, h) = self.read(|r| r.last_size);
        groove::stage(&frame(w, h)).art
    }

    /// Where the `n`th of three songs is on the sleeve, `part` of the way through.
    fn groove(&mut self, n: usize, part: f32) -> (f32, f32) {
        let art = self.art();
        let t = Timeline::new([61_000; 3]).unwrap().at(n, (61_000.0 * part) as u64);
        let (x, y) = groove::spot(t, groove::turns(art.w));
        (art.x + art.w * (x + 1.0) / 2.0, art.y + art.h * (y + 1.0) / 2.0)
    }

    pub(super) fn point(&mut self, (x, y): (f32, f32)) {
        self.cx.simulate_mouse_move(point(px(x), px(y)), None, Modifiers::default());
        self.cx.run_until_parked();
    }

    fn aimed(&mut self) -> Option<usize> {
        self.read(|r| r.immersive.state().1)
    }

    /// Goes on with V until `style` shows.
    pub(super) fn turns_to(&mut self, style: ListeningStyle) {
        for _ in ListeningStyle::ALL {
            if self.read(|r| r.listening_style()) == style {
                return;
            }
            self.keys("v");
        }
        assert_eq!(self.read(|r| r.listening_style()), style);
    }

    pub(super) fn rests(&mut self) -> bool {
        self.read(|r| r.immersive.rests())
    }

    /// The library answers with every cover that is asked for.
    fn covers_come(&mut self) {
        let grey = Arc::new(image::RgbaImage::from_pixel(256, 256, image::Rgba([120, 120, 120, 255])));
        for _ in 0..20 {
            for CoverRequest { key, size } in self.read(|r| r.covers.queued().to_vec()) {
                self.root.update(self.cx, |r, cx| r.cover_arrived(key, size, grey.clone(), cx));
            }
            self.cx.run_until_parked();
            self.frame();
        }
    }

    pub(super) fn leave_alone(&mut self) {
        self.root.update(self.cx, |r, cx| {
            r.immersive.leave_alone();
            cx.notify();
        });
        self.cx.run_until_parked();
        self.frame();
    }
}

#[gpui::test]
fn exploring_the_sleeve_and_its_songs_plays_nothing(cx: &mut TestAppContext) {
    let mut app = tried(cx, MotionPref::Full);
    app.listens();
    let at = app.groove(2, 0.5);
    app.point(at);
    assert_eq!(app.aimed(), Some(2));
    app.point((2.0, 2.0));
    assert_eq!(app.aimed(), None);
    app.keys("down");
    assert_eq!(app.aimed(), Some(2), "from the one that plays");
    app.keys("home");
    assert_eq!(app.aimed(), Some(0));
    assert_eq!(app.sent(), [""; 0]);
}

#[gpui::test]
fn a_click_plays_a_song_where_it_is_queued_and_there_is_a_way_back(cx: &mut TestAppContext) {
    let mut app = tried(cx, MotionPref::Full);
    app.listens();
    app.plays(2, "Alpha 2", true, 14_000);
    let _ = app.sent();
    let at = app.groove(2, 0.5);
    app.click(at);
    app.cx.run_until_parked();
    let sent = app.sent();
    assert_eq!(sent.len(), 1, "one song of the queue, from its start: {sent:?}");
    assert!(sent[0].to_lowercase().contains("jump"), "{sent:?}");
    assert!(app.read(|r| r.immersive.state().3).is_some_and(|ms| ms >= 14_000));

    app.plays(3, "Alpha 3", true, 1_000);
    let _ = app.sent();
    app.keys("b");
    let sent = app.sent();
    assert_eq!(sent.len(), 2, "to the song, and to its second: {sent:?}");
    assert_eq!(app.read(|r| r.immersive.state().3), None);
}

#[gpui::test]
fn a_song_that_is_not_queued_is_the_only_one_added(cx: &mut TestAppContext) {
    let mut app = tried(cx, MotionPref::Full);
    app.queue_is(&["Alpha 2", "Bravo 1"], 0);
    app.plays(1, "Alpha 2", true, 0);
    app.keys("f g");
    app.cut();
    let _ = app.sent();
    app.keys("down enter");
    let cmds = app.read(|r| r.sent.borrow_mut().drain(..).collect::<Vec<_>>());
    let [phlow_audio::AudioCmd::Insert { items, after: None }, phlow_audio::AudioCmd::Jump(key)] = &cmds[..] else {
        panic!("{cmds:?}");
    };
    assert_eq!((items.len(), items[0].key), (1, *key));
}

#[gpui::test]
fn in_the_song_that_plays_a_click_goes_to_that_moment(cx: &mut TestAppContext) {
    let mut app = tried(cx, MotionPref::Full);
    app.listens();
    let at = app.groove(1, 0.5);
    app.click(at);
    app.cx.run_until_parked();
    let shown = app.read(|r| r.player.position(Instant::now())).unwrap();
    assert!((28_000..=33_000).contains(&shown), "{shown}");
    assert!(app.sent().iter().all(|c| !c.to_lowercase().contains("jump")));
}

#[gpui::test]
fn a_needle_let_go_of_beside_the_sleeve_or_escaped_changes_nothing(cx: &mut TestAppContext) {
    let mut app = tried(cx, MotionPref::Full);
    app.resize(WIDE.0, WIDE.1);
    app.listens();
    let (x, y) = app.groove(1, 0.5);
    let art = app.art();
    app.press(x, y);
    app.drag(x + 20.0, y + 20.0);
    let off = art.x + art.w + 60.0;
    app.drag(off, art.y + 40.0);
    app.release(off, art.y + 40.0);
    assert_eq!(app.sent(), [""; 0]);

    app.press(x, y);
    app.drag(x + 20.0, y + 20.0);
    app.keys("escape");
    app.release(x + 20.0, y + 20.0);
    app.cx.run_until_parked();
    assert_eq!(app.sent(), [""; 0]);
    assert!(app.read(|r| r.listening()), "Escape was the needle's");
}

#[gpui::test]
fn the_sleeve_gets_its_colour_back_as_it_is_heard(cx: &mut TestAppContext) {
    let mut app = tried(cx, MotionPref::Full);
    app.listens();
    let before = app.read(|r| r.immersive.parts_heard());
    for ms in (0..=30_000).step_by(2_000) {
        app.plays(2, "Alpha 2", true, ms);
    }
    app.root.update(app.cx, |_, cx| cx.notify());
    app.cx.run_until_parked();
    let after = app.read(|r| r.immersive.parts_heard());
    let sixth = PARTS * 30 / 183;
    assert!(before < 100 && (sixth - 50..sixth + 50).contains(&after), "{before} and then {after}");
}

#[gpui::test]
fn left_alone_only_the_record_stays_and_the_first_press_only_wakes(cx: &mut TestAppContext) {
    let mut app = tried(cx, MotionPref::Reduced);
    app.listens();
    app.leave_alone();
    assert!(app.rests());
    let play = app.middle_of(Part::Play);
    app.click(play);
    app.cx.run_until_parked();
    assert!(!app.rests());
    assert_eq!(app.sent(), [""; 0], "nobody could see the button");
    app.click(play);
    app.cx.run_until_parked();
    assert_eq!(app.sent().len(), 1);

    app.leave_alone();
    assert!(app.rests());
    app.keys("space");
    assert!(!app.rests());
    assert_eq!(app.sent().len(), 1, "a key does what it says at once");

    app.leave_alone();
    app.keys("q");
    app.leave_alone();
    assert!(!app.rests(), "not under the open queue");
    app.keys("q");
    app.plays(2, "Alpha 2", false, 0);
    app.leave_alone();
    assert!(!app.rests(), "and not while it is paused");
}

#[gpui::test]
fn the_queue_opens_over_it_and_closes_to_it(cx: &mut TestAppContext) {
    let mut app = tried(cx, MotionPref::Full);
    app.listens();
    let open = |app: &mut App<'_>| app.read(|r| (r.listening(), r.browse.queue_open));
    app.keys("q");
    assert_eq!(open(&mut app), (true, true));
    app.keys("escape");
    assert_eq!(open(&mut app), (true, false));
    app.press_part(Part::Queue);
    assert_eq!(open(&mut app), (true, true));
    app.keys("q escape");
    assert_eq!(open(&mut app), (false, false));
}

#[gpui::test]
fn the_plain_sleeve_is_one_key_away(cx: &mut TestAppContext) {
    let mut app = tried(cx, MotionPref::Reduced);
    app.listens();
    app.keys("g");
    assert!(app.read(|r| r.immersive.state().2));
    let at = app.groove(2, 0.5);
    app.click(at);
    app.cx.run_until_parked();
    assert_eq!((app.aimed(), app.sent()), (None, vec![]), "it is only a picture now");
    app.keys("g");
    app.point(at);
    assert_eq!(app.aimed(), Some(2));
}

#[gpui::test]
fn going_from_one_view_to_the_other_keeps_the_music_and_lets_go_of_the_sleeve(cx: &mut TestAppContext) {
    let mut app = tried(cx, MotionPref::Full);
    app.listens();
    app.keys("down");
    let set = |app: &mut App<'_>, on: bool| {
        let root = app.root.clone();
        app.cx.update(|window, cx| {
            root.update(cx, |r, cx| {
                let to = if on { Experiments::with([Experiment::Listening]) } else { Experiments::none() };
                r.set_experiments(to, window, cx);
            })
        });
        app.cx.run_until_parked();
        app.frame();
    };
    set(&mut app, false);
    assert!(app.read(|r| r.listening() && !r.immersive() && r.queue_place().is_some()));
    assert_eq!(app.read(|r| r.immersive.state()), (false, None, false, None));
    app.keys("q");
    assert!(!app.read(|r| r.browse.queue_open), "it stands beside the record again");
    set(&mut app, true);
    app.cut();
    assert!(app.read(|r| r.immersive() && r.queue_place().is_none()));
    app.keys("f");
    assert!(!app.read(|r| matches!(r.browse.view(), View::Listening { .. })));
    assert!(!app.read(|r| r.immersive.state().0), "nothing of it stays behind");
    assert_eq!(app.sent(), [""; 0]);
}

#[gpui::test]
fn it_draws_in_every_window(cx: &mut TestAppContext) {
    let mut app = tried(cx, MotionPref::Full);
    app.listens();
    for (w, h) in [(2560.0, 1440.0), WIDE, (900.0, 600.0), (420.0, 880.0), (360.0, 520.0)] {
        app.resize(w, h);
        app.frame();
        let at = app.groove(1, 0.5);
        app.point(at);
        app.frame();
    }
    assert_eq!(app.sent(), [""; 0]);
}

/// What the room shows now, and how strongly.
fn ground(r: &mut PhlowRoot) -> Option<(crate::light::RoomKey, bool, f32)> {
    let now = Instant::now();
    let strength = r.dimmer.at(now);
    r.room.sample(now).map(|s| (s.to_key, s.from_key == s.to_key, strength))
}

#[gpui::test]
fn a_listening_view_has_its_own_light_of_the_cover_awake_and_at_rest(cx: &mut TestAppContext) {
    use crate::light::{Art, RoomKey};
    TRIED.set(Experiments::parse("playbar,overtones").unwrap());
    let key = CoverKey(7);
    let mut app = open_with(cx, library(&["Alpha"], 1, |_| Some(key)), MotionPref::Reduced);
    let grey = Arc::new(image::RgbaImage::from_pixel(256, 256, image::Rgba([120, 120, 120, 255])));
    app.root.update(app.cx, |r, cx| r.cover_arrived(key, VariantSize::S256, grey, cx));
    app.settle();
    let shown = |app: &mut App<'_>| {
        app.cx.run_until_parked();
        app.frame();
        // The shade is baked in only where that does not cost a fine light its dither.
        assert!(app.read(|r| r.room_images.iter().all(|i| {
            let RoomKey::Cover(Art { tinge, .. }) = i.key else { return true };
            i.shaded.is_none() == tinge.is_some_and(|t| t.low.is_some())
        })));
        let Some((RoomKey::Cover(Art { tinge, .. }), true, strength)) = app.root.update(app.cx, |r, _| ground(r)) else {
            panic!("the room has no steady light");
        };
        (tinge, strength)
    };
    assert_eq!(shown(&mut app).0, None, "the covers keep the light they had");
    app.plays_album("Alpha");
    app.keys("f");
    assert!(app.read(|r| r.overtones_on()));
    let awake = shown(&mut app);
    assert!(awake.0.is_some_and(|t| t.low.is_some()), "{awake:?}");
    app.leave_alone();
    assert!(app.rests());
    assert_eq!(shown(&mut app), awake);

    // The theme has another colour for a cover without one.
    let mut theme = phlow_theme::builtin_glass();
    theme.tokens.room_substrate = phlow_theme::Rgba::rgb8(0x20, 0x30, 0x20, 1.0);
    app.root.update(app.cx, |r, cx| {
        r.inbox.lock().unwrap().push(crate::bridge::UiEvent::Theme(Ok(Arc::new(theme))));
        r.drain(cx);
    });
    let green = shown(&mut app).0;
    assert!(green.is_some() && green != awake.0, "{green:?}");
    app.keys("f");
    assert_eq!(shown(&mut app).0, None);
}

/// Nothing asks for the deck while it is faded out, and the next song starts all the same.
#[gpui::test]
fn the_deck_is_ready_for_a_song_that_started_while_it_was_away(cx: &mut TestAppContext) {
    let key = |t: &str| Some(CoverKey(t.as_bytes()[0] as u128));
    for style in ["playbar,overtones", "playbar,line-by-line"] {
        TRIED.set(Experiments::parse(style).unwrap());
        let mut app = open_with(cx, library(&["Alpha", "Bravo"], 1, key), MotionPref::Reduced);
        app.queue_is(&["Alpha 1", "Bravo 1"], 0);
        app.plays(1, "Alpha 1", true, 0);
        app.keys("f");
        app.covers_come();
        let of = |app: &mut App<'_>| app.read(|r| (r.thumb_settled(), r.player.ribbon_of().and_then(|(cover, ..)| cover)));
        assert_eq!(of(&mut app), (true, key("Alpha")), "{style}");
        app.leave_alone();
        assert!(app.rests());
        app.queue_is(&["Alpha 1", "Bravo 1"], 1);
        app.plays(2, "Bravo 1", true, 0);
        app.covers_come();
        assert!(app.rests());
        assert_eq!(of(&mut app), (true, key("Bravo")), "{style}");
        assert!(app.read(|r| r.player.pictured()), "{style}");
    }
}

/// The needle does not come from where it was when the deck went.
#[gpui::test]
fn a_pause_during_a_rest_brings_the_needle_back_in_its_place(cx: &mut TestAppContext) {
    for style in ["playbar,overtones", "playbar,line-by-line"] {
        TRIED.set(Experiments::parse(style).unwrap());
        let mut app = open_with(cx, library(&TITLES, 1, |_| None), MotionPref::Full);
        app.resize(1440.0, 900.0);
        app.plays_album("Alpha");
        app.keys("f");
        app.wait(400);
        app.frame();
        app.leave_alone();
        app.wait(1000);
        app.frame();
        assert!(app.rests() && app.read(|r| r.listening_awake(Instant::now())) <= 0.0, "{style}");
        app.plays(2, "Alpha 2", false, 60_000);
        assert!(!app.rests(), "{style}");
        assert_eq!(app.read(|r| r.player.needle_off()), 0.0, "{style}");
    }
}

/// The glass of the deck keeps its edge while it is faded out.
#[gpui::test]
fn the_glass_of_the_deck_is_not_made_again_after_a_rest(cx: &mut TestAppContext) {
    TRIED.set(Experiments::parse("overtones").unwrap());
    let mut app = open_with(cx, library(&TITLES, 1, |_| None), MotionPref::Reduced);
    app.resize(1440.0, 900.0);
    app.wait(200);
    app.plays_album("Alpha");
    app.keys("f");
    app.frame();
    let edge = |app: &mut App<'_>| app.read(|r| r.overlays.of(GlassKind::Player));
    let before = edge(&mut app);
    assert_eq!(before.len(), 1);
    app.leave_alone();
    app.frame();
    assert!(app.rests());
    let after = edge(&mut app);
    assert!(after.len() == 1 && Arc::ptr_eq(&after[0], &before[0]));
}

/// Without motion the deck goes in one frame, and says nothing of the pointer it had.
#[gpui::test]
fn what_was_pointed_at_is_forgotten_with_the_deck(cx: &mut TestAppContext) {
    TRIED.set(Experiments::parse("playbar,controls,overtones").unwrap());
    let mut app = open_with(cx, library(&TITLES, 1, |_| None), MotionPref::Reduced);
    app.resize(1440.0, 900.0);
    app.plays_album("Alpha");
    app.keys("f");
    let seek = app.middle_of(Part::Seek);
    app.point(seek);
    assert_eq!(app.read(|r| r.hovered), Some(Tip::Deck(Part::Seek)));
    app.leave_alone();
    assert!(app.rests());
    // The first that is heard of the pointer is already elsewhere.
    app.point((700.0, 300.0));
    assert!(!app.rests());
    assert_eq!(app.read(|r| r.hovered), None);

    // The gap after the queue button keeps its highlight, but not over a rest.
    let (queue, expand) = app.read(|r| (r.player.rect(Part::Queue).unwrap(), r.player.rect(Part::Expand).unwrap()));
    app.point(middle(queue));
    app.point(((queue.x + queue.w + expand.x) / 2.0, middle(queue).1));
    assert!(app.read(|r| r.keys.crossing.is_some()));
    app.leave_alone();
    app.point((700.0, 300.0));
    assert!(app.read(|r| r.keys.crossing.is_none()));
}

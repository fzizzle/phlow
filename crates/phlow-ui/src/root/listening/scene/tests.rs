//! The place of a scene in the window. GPUI's test window has no renderer, so where a picture has
//! to be drawn a `Card` does what the renderer would do.

use std::ops::{Deref, DerefMut};

use gpui::WindowVisibility;
use phlow_audio::{RowsBuilder, StreamSpec};
use phlow_live::{Build, Slots, State, Wanted, index_of, wgpu};
use phlow_scenes::{Feed, PLAIN, Place, Rect as At, Scene, Space, Stand, Words};

use super::super::listening::inside::{KIND, SCENE};
use super::*;
use crate::experiments::ListeningStyle;

const WIDE: (f32, f32) = (1600.0, 1000.0);
/// 60 letters and the number of the song.
const LONG: &str = "The slow unfolding of a very long evening beside still water";

fn cover_of(title: &str) -> Option<CoverKey> {
    Some(CoverKey(title.bytes().fold(7, |h: u128, b| h.wrapping_mul(31).wrapping_add(u128::from(b)))))
}

/// A window with a scene, and what is left to clean up on this thread.
struct Stage<'a> {
    app: App<'a>,
    card: Option<Card>,
    /// The last turn. The app reads the real time, and its timers run by the test's.
    turned: Instant,
}

impl<'a> Deref for Stage<'a> {
    type Target = App<'a>;
    fn deref(&self) -> &App<'a> {
        &self.app
    }
}

impl DerefMut for Stage<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.app
    }
}

impl Drop for Stage<'_> {
    fn drop(&mut self) {
        SCENE.set(None);
        KIND.set(wgpu::DeviceType::Other);
    }
}

/// The second song of the first of `titles`, in a window of 1600 x 1000, before the listening
/// view is opened. All covers fail unless `covers`.
fn stage<'a>(cx: &'a mut TestAppContext, scene: &'static Scene, titles: &[&str], motion: MotionPref, covers: bool) -> Stage<'a> {
    cx.executor().allow_parking();
    SCENE.set(Some(scene));
    TRIED.set(Experiments::parse("playbar,still-water").unwrap());
    let snap = library(titles, 1, |title| cover_of(title).filter(|_| covers));
    let mut app = open_with(cx, snap, motion);
    app.resize(WIDE.0, WIDE.1);
    app.plays_album(titles[0]);
    Stage { app, card: None, turned: Instant::now() }
}

/// The same, open, and with a card where `card`.
fn watch<'a>(cx: &'a mut TestAppContext, scene: &'static Scene, motion: MotionPref, card: bool) -> Stage<'a> {
    let mut stage = stage(cx, scene, &["Alpha", "Bravo"], motion, false);
    stage.card = card.then(Card::open);
    stage.keys("f");
    assert!(stage.read(|r| r.scene_on()));
    if card {
        stage.until("ready", |r| r.scene.state() == Some(State::Ready));
    }
    stage
}

impl Stage<'_> {
    /// One turn of the window and of its renderer.
    fn turn(&mut self) {
        std::thread::sleep(Duration::from_millis(8));
        let now = Instant::now();
        // A little slower than the real time: no timer may end before its time has come, or what
        // waits for it goes on waiting. The app sets them after its work, by what is left then.
        let passed = now - std::mem::replace(&mut self.turned, now);
        self.app.cx.executor().advance_clock(passed.mul_f32(0.95));
        self.app.frame();
        self.draw();
        self.app.cx.run_until_parked();
    }

    fn draw(&mut self) {
        let shown = self.app.read(|r| Some((r.scene.image_id()?, r.scene.seen().strength > 0.0)));
        if let Some(card) = &mut self.card {
            card.draw(shown);
        }
    }

    fn turns(&mut self, ms: u64) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            self.turn();
        }
    }

    fn until(&mut self, what: &str, done: impl Fn(&PhlowRoot) -> bool) {
        let start = Instant::now();
        while !self.app.read(&done) {
            assert!(start.elapsed() < Duration::from_secs(20), "it was never {what}");
            self.turn();
        }
    }

    /// Until the sleeve is in its place, and the small cover back in the playbar.
    fn landed(&mut self) {
        self.until("landed", |r| r.flight_now().is_none() && r.bar_cover(Instant::now()) == 1.0);
    }

    /// The pictures drawn so far.
    fn pictures(&self) -> u64 {
        self.card.as_ref().unwrap().slots.submits()
    }

    fn frames(&mut self) -> usize {
        self.app.read(|r| r.scene.seen().frames)
    }

    fn feed(&mut self) -> Arc<Feed> {
        self.app.read(|r| r.scene.feed().cloned()).expect("a feed")
    }

    /// The title that is shown, and the shape of the cover that the scene has for it.
    fn feed_song(&mut self) -> (String, f32) {
        let ratio = self.app.read(|r| r.scene.shape()).unwrap();
        (self.title(), ratio)
    }

    fn sleeve(&mut self) -> At {
        self.app.read(|r| r.scene.seen().sleeve)
    }

    fn words(&mut self) -> Vec<(String, At, f32)> {
        self.app.read(|r| r.scene.seen().words())
    }

    fn title(&mut self) -> String {
        self.app.read(|r| r.scene.title().unwrap_or_default().to_owned())
    }

    /// The library answers with every cover that is asked for, but not with those of `without`.
    fn covers(&mut self, without: &[&str], w: u32, h: u32) {
        self.covers_up_to(VariantSize::S512, without, w, h);
    }

    /// The same, but only with sizes up to `most`.
    fn covers_up_to(&mut self, most: VariantSize, without: &[&str], w: u32, h: u32) {
        let image = Arc::new(image::RgbaImage::from_pixel(w, h, image::Rgba([180, 60, 40, 255])));
        let held: Vec<_> = without.iter().filter_map(|title| cover_of(title)).collect();
        for _ in 0..6 {
            for CoverRequest { key, size } in self.app.read(|r| r.covers.queued().to_vec()) {
                if !held.contains(&key) && size.px() <= most.px() {
                    self.app.root.update(self.app.cx, |r, cx| r.cover_arrived(key, size, image.clone(), cx));
                }
            }
            for key in self.app.read(|r| r.scene.asked_whole()) {
                if !held.contains(&key) {
                    self.whole(key, None);
                }
            }
            self.app.cx.run_until_parked();
            self.app.frame();
        }
    }

    /// The library answers for a whole cover, with a picture of this size if there is one.
    fn whole(&mut self, key: CoverKey, size: Option<(u32, u32)>) {
        let image = size.map(|(w, h)| Arc::new(image::RgbaImage::from_pixel(w, h, image::Rgba([40, 60, 180, 255]))));
        self.app.root.update(self.app.cx, |r, cx| r.whole_arrived(key, image, cx));
    }

    fn choose(&mut self, style: ListeningStyle) {
        let root = self.app.root.clone();
        self.app.cx.update(|window, cx| root.update(cx, |r, cx| r.choose_listening_style(style, window, cx)));
    }

    /// Whether the uppermost sleeve has its picture, and how strong it is.
    fn top(&mut self) -> Option<(bool, f32)> {
        self.app.read(|r| r.scene.seen().top)
    }

    /// The open sheet, if any.
    fn sheet(&mut self) -> Rect {
        self.app.read(|r| {
            let f = r.frame_now(r.last_size.0, r.last_size.1);
            if r.browse.queue_open { r.sheet_rect(&f) } else { r.help_place(&f).panel }
        })
    }

    fn bar(&mut self) -> f32 {
        self.feed().get().layout.bar
    }
}

struct Card {
    device: wgpu::Device,
    queue: wgpu::Queue,
    slots: Slots,
}

impl Card {
    /// A device with the limits that GPUI asks for.
    fn open() -> Self {
        let (device, queue) = futures::executor::block_on(async {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends: wgpu::Backends::VULKAN | wgpu::Backends::GL | wgpu::Backends::METAL,
                // Without names for the driver: the Vulkan loader of Ubuntu 26.04 crashes when one test
                // names a buffer while another one opens an instance of its own.
                flags: wgpu::InstanceFlags::default() | wgpu::InstanceFlags::DISCARD_HAL_LABELS,
                backend_options: wgpu::BackendOptions::default(),
                memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
                display: None,
            });
            let options = wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            };
            let adapter = instance.request_adapter(&options).await.expect("a graphics card");
            let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()).using_alignment(adapter.limits());
            let wanted = wgpu::DeviceDescriptor {
                label: Some("scene in a window"),
                required_features: wgpu::Features::empty(),
                required_limits: limits,
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                trace: wgpu::Trace::Off,
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
                default_queue: wgpu::QueueDescriptor::default(),
            };
            adapter.request_device(&wanted).await.expect("a device")
        });
        Self { device, queue, slots: Slots::default() }
    }

    fn draw(&mut self, shown: Option<(usize, bool)>) {
        let wanted = shown.map(|(id, visible)| Wanted { index: index_of(id).expect("a live picture"), place: [320, 200], visible });
        self.slots.draw(&self.device, &self.queue, wanted.as_slice());
        self.device.poll(wgpu::PollType::Poll).unwrap();
    }
}

fn broken(_: Arc<Feed>) -> Arc<Build> {
    Arc::new(|_, _| Err(std::io::Error::other("no such\n  shader").into()))
}

static BROKEN: Scene = Scene { build: broken, ..PLAIN };
static AT_ONCE: Scene = Scene { fade: Duration::ZERO, ..PLAIN };
static PRINTS: Scene = Scene { picture: true, ..PLAIN };
static HIGH: Scene = Scene { place: high, ..PLAIN };
static OWN_PRESSES: Scene = Scene { button: false, ..PLAIN };
static HEARS_PRESSES: Scene = Scene { hand: false, ..PLAIN };
static RESTING: Scene = Scene { place: at_the_foot, ..PLAIN };
static UNDER: Scene = Scene { place: under, ..PLAIN };
static BESIDE: Scene = Scene { place: beside, ..PLAIN };

/// Words that stand where the playbar was.
fn at_the_foot(space: &Space) -> Place {
    let place = (PLAIN.place)(space);
    let at = At { x: 24.0, y: space.bar - 10.0, w: 600.0, h: 90.0 };
    Place { words: Words { at, resting: true, centred: false, ..place.words }, ..place }
}

/// As high as the highest of the scenes stands in a low window.
fn high(space: &Space) -> Place {
    let place = (PLAIN.place)(space);
    Place { sleeve: At { y: 16.0, ..place.sleeve }, ..place }
}

fn under(space: &Space) -> Place {
    let place = (PLAIN.place)(space);
    Place { words: Words { swap: Duration::from_millis(60), ..place.words }, ..place }
}

fn beside(space: &Space) -> Place {
    let side = space.size[0].min(space.bar) * 0.4;
    let sleeve = At { x: 40.0, y: (space.bar - side) / 2.0, w: side, h: side };
    let x = sleeve.x + side + 30.0;
    let at = At { x, y: sleeve.y, w: space.size[0] - x - 40.0, h: side };
    let words = (PLAIN.place)(space).words;
    Place { sleeve, words: Words { at, stand: Stand::Middle, centred: false, swap: Duration::from_millis(60), ..words } }
}

fn right(r: At) -> f32 {
    r.x + r.w
}

// -------------------------------------------------------------------- the song

#[gpui::test]
fn the_old_song_stays_until_the_new_cover_is_there(cx: &mut TestAppContext) {
    let mut app = stage(cx, &PLAIN, &["Alpha", "Bravo", "Charlie"], MotionPref::Reduced, true);
    app.queue_is(&["Alpha 2", "Bravo 1", "Charlie 1"], 0);
    app.plays(1, "Alpha 2", true, 0);
    app.keys("f");
    app.covers(&["Bravo", "Charlie"], 512, 512);
    app.until("there", |r| r.scene.title() == Some("Alpha 2") && r.scene.covers() == 1);
    let (feed, came) = (app.feed(), Instant::now());
    let mut heard = feed.get().clock.heard(came);
    app.queue_is(&["Alpha 2", "Bravo 1", "Charlie 1"], 1);
    app.plays(2, "Bravo 1", true, 0);
    loop {
        app.turn();
        let (title, now) = (app.title(), Instant::now());
        if now - came >= Duration::from_millis(390) {
            break;
        }
        assert_eq!(title, "Alpha 2", "after {:?}", now - came);
        let next = feed.get().clock.heard(now);
        assert!(next >= heard && feed.get().clock.playing, "its clock goes on");
        heard = next;
    }
    app.until("the next song", |r| r.scene.title() == Some("Bravo 1"));
    assert!(came.elapsed() < Duration::from_millis(600), "it waited for {:?}", came.elapsed());
    let song = feed.get().song.clone();
    assert!(song.cover.missing && song.key == 2);
    assert!(feed.get().clock.heard(Instant::now()) < 5.0, "and its own clock");

    app.covers(&[], 512, 512);
    app.until("read", |r| r.scene.covers() == 2);
    app.turn();
    let song = feed.get().song.clone();
    assert!(!song.cover.missing && song.key == 2);

    // Its cover was read ahead, so the next one is there in the frame in which it plays.
    let ahead = feed.get().next.clone().expect("the next song");
    app.queue_is(&["Alpha 2", "Bravo 1", "Charlie 1"], 2);
    app.plays(3, "Charlie 1", true, 0);
    assert_eq!(app.title(), "Charlie 1");
    assert!(Arc::ptr_eq(&ahead, &feed.get().song), "and it is the song that was announced");
}

/// To a scene another cover is another record.
#[gpui::test]
fn an_album_without_a_cover_stays_the_same_record(cx: &mut TestAppContext) {
    let mut app = stage(cx, &PLAIN, &["Alpha"], MotionPref::Full, false);
    let songs = ["Alpha 1", "Alpha 2", "Alpha 1", "Alpha 2"];
    app.queue_is(&songs, 0);
    app.plays(1, songs[0], true, 0);
    app.keys("f");
    app.until("begun", |r| r.scene.feed().is_some());
    let feed = app.feed();
    let first = feed.get().song.cover.clone();
    assert!(first.missing);
    for (i, song) in songs.iter().enumerate().skip(1) {
        app.queue_is(&songs, i);
        app.plays(i as u64 + 1, song, true, 0);
        app.turn();
        let now = feed.get();
        assert_eq!(now.song.key, i as u64 + 1);
        assert!(Arc::ptr_eq(&first, &now.song.cover), "at song {}", i + 1);
        assert!(now.next.iter().all(|next| Arc::ptr_eq(&first, &next.cover)));
        assert_eq!(app.read(|r| r.scene.sleeves()), 1);
    }
}

#[gpui::test]
fn ten_quick_steps_end_on_the_last(cx: &mut TestAppContext) {
    let titles: Vec<String> = (0..11).map(|n| format!("Record {n}")).collect();
    let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
    let mut app = stage(cx, &PLAIN, &titles, MotionPref::Full, true);
    let songs: Vec<String> = titles.iter().map(|title| format!("{title} 1")).collect();
    let songs: Vec<&str> = songs.iter().map(String::as_str).collect();
    app.queue_is(&songs, 0);
    app.plays(1, songs[0], true, 0);
    app.keys("f");
    app.covers(&[], 512, 512);
    for (i, song) in songs.iter().enumerate().skip(1) {
        app.queue_is(&songs, i);
        app.plays(i as u64 + 1, song, true, 0);
        app.covers(&[], 512, 512);
        assert!(app.read(|r| r.scene.covers() <= 2 && r.scene.sleeves() <= 4));
        assert_eq!(app.read(|r| r.scene.lowest()), 1.0, "the ground never shows through");
    }
    app.turns(900);
    assert_eq!(app.title(), *songs.last().unwrap());
    assert_eq!(app.read(|r| (r.scene.sleeves(), r.scene.covers() <= 2)), (1, true));
}

/// The cover that was looked at stays in sight, whichever view comes.
#[gpui::test]
fn the_first_frame_of_a_view_has_the_cover_and_the_words(cx: &mut TestAppContext) {
    let mut app = stage(cx, &PLAIN, &["Alpha"], MotionPref::Full, true);
    app.choose(ListeningStyle::Sleeve);
    app.keys("f");
    app.covers(&[], 512, 400);
    for style in [ListeningStyle::StillWater, ListeningStyle::PaintedWall] {
        app.choose(style);
        assert_eq!((app.top(), app.words()[0].2), (Some((true, 1.0)), 1.0), "{style:?}");
        assert!((app.sleeve().w / app.sleeve().h - 1.28).abs() < 0.03);
        assert!(app.read(|r| r.scene.feed().is_none()), "its picture waits for the cover");
        app.until("begun", |r| r.scene.feed().is_some());
        assert_eq!(app.read(|r| r.scene.covers()), 1, "and is made from it");
        for _ in 0..30 {
            app.turn();
            assert_eq!((app.top(), app.read(|r| r.scene.sleeves())), (Some((true, 1.0)), 1), "{style:?}");
        }
    }
}

#[gpui::test]
fn a_first_cover_that_is_late_fades_in(cx: &mut TestAppContext) {
    let mut app = stage(cx, &PLAIN, &["Alpha"], MotionPref::Full, true);
    app.keys("f");
    assert_eq!((app.top(), app.words()[0].0.as_str()), (Some((false, 1.0)), "Alpha 2"));
    app.turns(200);
    assert!(app.read(|r| r.scene.feed().is_none()));
    app.until("begun", |r| r.scene.feed().is_some());
    assert!(app.feed().get().song.cover.missing);
    app.covers(&[], 512, 512);
    app.until("read", |r| r.scene.feed().is_some_and(|feed| !feed.get().song.cover.missing));
    app.until("whole", |r| r.scene.seen().top == Some((true, 1.0)) && r.scene.sleeves() == 1);
}

#[gpui::test]
fn a_larger_copy_takes_the_place_of_a_small_one(cx: &mut TestAppContext) {
    for (scene, again) in [(&PRINTS, true), (&PLAIN, false)] {
        let mut app = stage(cx, scene, &["Alpha"], MotionPref::Reduced, true);
        app.keys("f");
        app.covers_up_to(VariantSize::S256, &[], 128, 256);
        app.until("read small", |r| r.scene.covers() == 1);
        app.turn();
        let small = app.feed().get().song.cover.clone();
        assert!(!small.missing);
        app.covers(&[], 280, 512);
        app.turns(100);
        let large = app.feed().get().song.cover.clone();
        assert_eq!(!Arc::ptr_eq(&small, &large), again);
        assert_eq!(app.read(|r| (r.scene.covers(), r.scene.sleeves(), r.scene.shape())), (1, 1, Some(large.ratio)));
        assert_eq!(large.ratio > small.ratio, again);
    }
}

#[gpui::test]
fn a_cover_that_is_not_square_is_shown_whole(cx: &mut TestAppContext) {
    let titles = ["Alpha", "Bravo"];
    let [alpha, bravo] = titles.map(|title| cover_of(title).unwrap());
    let mut app = stage(cx, &PLAIN, &titles, MotionPref::Full, true);
    app.choose(ListeningStyle::Sleeve);
    app.queue_is(&["Alpha 2", "Bravo 1"], 0);
    app.plays(1, "Alpha 2", true, 0);
    app.keys("f");
    app.turns(50);
    assert!(app.read(|r| r.scene.asked_whole().is_empty()), "only a scene wants one");
    app.keys("f");
    app.covers(&[], 512, 512);
    app.choose(ListeningStyle::StillWater);
    app.keys("f");
    assert_eq!(app.read(|r| r.scene.asked_whole()), [alpha, bravo], "that of the song first");
    assert!(app.read(|r| r.scene_has_whole(alpha)), "no large square is made meanwhile");
    app.whole(alpha, Some((1024, 548)));
    app.whole(bravo, Some((500, 447)));
    app.until("read", |r| r.scene.whole().is_some());
    let ratio = 1024.0 / 548.0;
    assert!((app.feed().get().song.cover.ratio - ratio).abs() < 1e-3, "the picture has all of it");
    assert!(app.read(|r| r.scene.opened()).unwrap() < ratio, "its sides come out");
    assert!(app.read(|r| r.scene_has_whole(alpha)));
    app.until("read ahead", |r| r.scene.covers() == 2);
    let mut last = 0.0;
    app.until("open", |r| r.scene.opened().is_some_and(|now| now >= ratio - 1e-3));
    while let Some(at) = { app.turn(); app.read(|r| r.scene.seen().on_its_way) } {
        assert!(at.w / at.h >= last - 1e-3, "it opens all the way");
        last = at.w / at.h;
    }
    let sleeve = app.sleeve();
    assert!((sleeve.w / sleeve.h - ratio).abs() < 0.03);

    // The next one was read ahead: it is whole from its first frame.
    app.queue_is(&["Alpha 2", "Bravo 1"], 1);
    app.plays(2, "Bravo 1", true, 0);
    assert_eq!(app.title(), "Bravo 1");
    assert!((app.read(|r| r.scene.opened()).unwrap() - 500.0 / 447.0).abs() < 1e-3);
    app.turns(900);
    assert_eq!(app.read(|r| (r.scene.sleeves(), r.scene.covers())), (1, 1));

    // It goes home as a square, and nothing is kept.
    let whole = Arc::downgrade(&app.read(|r| r.scene.whole().cloned()).unwrap());
    app.plays(2, "Bravo 1", false, 2_000);
    app.turns(300);
    app.keys("f");
    let mut shape = f32::MAX;
    while app.read(|r| !r.scene.empty()) {
        if let Some(at) = app.read(|r| r.scene.seen().on_its_way) {
            assert!(at.w / at.h <= shape + 1e-3);
            shape = at.w / at.h;
        }
        app.turn();
    }
    assert!((shape - 1.0).abs() < 0.02, "it closed to {shape}");
    // Nothing plays: there are only the frames that somebody asks for.
    while app.app.cx.update(|window, cx| window.simulate_next_frame(cx)) > 0 {
        app.app.cx.run_until_parked();
    }
    assert!(app.read(|r| r.graveyard.is_empty()), "its pictures are let go of");
    assert!(whole.upgrade().is_none() && app.read(|r| !r.scene_has_whole(bravo)));
    app.whole(bravo, Some((500, 447)));
    assert!(app.read(|r| r.scene.empty() && !r.scene_has_whole(bravo)), "what comes too late is not kept either");
}

/// F again while the sides of the cover come out, and once more on the way home.
#[gpui::test]
fn a_whole_cover_turns_round_half_way(cx: &mut TestAppContext) {
    let mut app = stage(cx, &PLAIN, &["Alpha"], MotionPref::Full, true);
    let alpha = cover_of("Alpha").unwrap();
    app.covers(&[], 512, 512);
    app.keys("f");
    app.whole(alpha, Some((200, 107)));
    app.until("read", |r| r.scene.whole().is_some());
    let more = 200.0 / 107.0 - 1.0;
    let shape = |app: &mut Stage| {
        let at = app.read(|r| r.scene.seen().on_its_way).expect("it is on its way");
        (at.w / at.h - 1.0) / more
    };
    let (mut before, mut when) = (shape(&mut app), Instant::now());
    // From one frame to the next it goes no further than the time between them allows.
    let mut steady = |now: f32, what: &str| {
        let passed = when.elapsed().as_secs_f32();
        assert!((now - before).abs() < 0.02 + 13.0 * passed, "{what}: from {before} to {now} in {passed} s");
        (before, when) = (now, Instant::now());
    };
    let mut open = 0.0;
    while open < 0.4 {
        app.turn();
        open = shape(&mut app);
        steady(open, "it opens");
    }
    app.keys("f");
    steady(shape(&mut app), "it turns round");
    let mut closed = open;
    while closed > 0.2 {
        app.turn();
        closed = shape(&mut app);
        steady(closed, "it closes");
    }
    app.keys("f");
    steady(shape(&mut app), "it turns round again");
    assert!(app.read(|r| r.scene_on() && r.scene.whole().is_some()), "and the cover is still there");
    app.until("there", |r| r.scene.opened().is_some_and(|now| (now - 1.0 - more).abs() < 1e-3));
    app.turns(1_600);
    let sleeve = app.sleeve();
    assert!((sleeve.w / sleeve.h - 1.0 - more).abs() < 0.03);
}

#[gpui::test]
fn a_whole_cover_that_is_late_opens_the_square(cx: &mut TestAppContext) {
    let mut app = stage(cx, &PRINTS, &["Alpha"], MotionPref::Full, true);
    let alpha = cover_of("Alpha").unwrap();
    app.keys("f");
    // The square is there, and the library is slow with the rest.
    for size in [VariantSize::S256, VariantSize::S512] {
        let image = Arc::new(image::RgbaImage::from_pixel(256, 256, image::Rgba([180, 60, 40, 255])));
        app.app.root.update(app.app.cx, |r, cx| r.cover_arrived(alpha, size, image, cx));
        app.app.cx.run_until_parked();
    }
    app.until("begun", |r| r.scene.feed().is_some());
    app.turns(900);
    let old = app.feed().get().song.clone();
    assert!(old.cover.ratio == 1.0 && app.read(|r| r.scene.whole().is_none()));
    let before = app.sleeve();
    app.whole(alpha, Some((547, 1024)));
    app.until("read", |r| r.scene.whole().is_some());
    let new = app.feed().get().song.clone();
    assert_eq!((&new.record, new.key), (&old.record, old.key), "to the scene it is the same record");
    assert_eq!(app.read(|r| r.scene.sleeves()), 1, "and no other sleeve comes");
    assert!(app.read(|r| r.scene.opened()).unwrap() > 0.55);
    app.turns(600);
    assert!((app.read(|r| r.scene.opened()).unwrap() - 547.0 / 1024.0).abs() < 1e-3);
    assert!(app.sleeve().w < before.w);
}

#[gpui::test]
fn quick_songs_do_not_mix_up_their_covers(cx: &mut TestAppContext) {
    let titles: Vec<String> = (0..8).map(|n| format!("Record {n}")).collect();
    let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
    let mut app = stage(cx, &PLAIN, &titles, MotionPref::Full, true);
    let songs: Vec<String> = titles.iter().map(|title| format!("{title} 1")).collect();
    let songs: Vec<&str> = songs.iter().map(String::as_str).collect();
    // Each has a width of its own.
    let wide = |n: usize| 300 + 40 * n as u32;
    app.queue_is(&songs, 0);
    app.plays(1, songs[0], true, 0);
    app.keys("f");
    let mut late = Vec::new();
    for (i, song) in songs.iter().enumerate() {
        app.queue_is(&songs, i);
        app.plays(i as u64 + 1, song, true, 0);
        // Those of the song before come only now.
        for key in std::mem::replace(&mut late, app.read(|r| r.scene.asked_whole())) {
            let n = titles.iter().position(|title| cover_of(title) == Some(key)).unwrap();
            app.whole(key, Some((wide(n), 200)));
        }
        app.turn();
        assert!(app.read(|r| r.scene.covers() <= 2));
        let shown = app.feed_song();
        let n = titles.iter().position(|title| shown.0.starts_with(*title)).unwrap();
        assert!([1.0, wide(n) as f32 / 200.0].iter().any(|r| (shown.1 - r).abs() < 1e-3), "{shown:?}");
    }
    let last = titles.len() - 1;
    for key in late {
        let n = titles.iter().position(|title| cover_of(title) == Some(key)).unwrap();
        app.whole(key, Some((wide(n), 200)));
    }
    app.until("whole", |r| r.scene.whole().is_some() && r.scene.title() == Some(songs[last]));
    app.turns(900);
    assert_eq!(app.feed_song(), (songs[last].to_owned(), wide(last) as f32 / 200.0));
}

#[gpui::test]
fn the_whole_cover_of_the_song_that_plays_goes_first(cx: &mut TestAppContext) {
    let mut app = stage(cx, &PLAIN, &["Alpha", "Bravo"], MotionPref::Full, true);
    let [alpha, bravo] = ["Alpha", "Bravo"].map(|title| cover_of(title).unwrap());
    let songs = ["Alpha 2", "Bravo 1", "Alpha 1"];
    app.queue_is(&songs, 0);
    app.plays(1, songs[0], true, 0);
    app.keys("f");
    assert_eq!(app.read(|r| r.scene.asked_whole()), [alpha, bravo]);
    app.queue_is(&songs, 1);
    app.plays(2, songs[1], true, 0);
    app.turn();
    assert_eq!(app.read(|r| r.scene.asked_whole()), [bravo, alpha]);
    app.whole(bravo, None);
    app.turn();
    assert_eq!(app.read(|r| r.scene.asked_whole()), [alpha]);
    assert!(app.read(|r| !r.scene_has_whole(bravo)), "its large square is wanted after all");
}

#[test]
fn every_shape_leaves_room_for_the_words_and_the_bar() {
    use crate::layout::{frame_over, size_class};
    use crate::ribbon::{foot, place};
    for scene in [&phlow_scenes::still_water::SCENE, &phlow_scenes::painted_wall::SCENE] {
        for (w, h) in [(794.0, 1000.0), (1600.0, 1000.0), (420.0, 880.0)] {
            let bar = place(&frame_over(w, h, foot(size_class(w)))).top;
            for ratio in [1.87, 1.0 / 1.5, 1.12, 1.0] {
                let Place { sleeve, words } = super::super::listening::inside::under_a_strip(0.0, scene, &Space { size: [w, h], bar, ratio });
                let at = format!("{ratio} in {w} x {h}: {sleeve:?}, words {:?}", words.at);
                assert!((sleeve.w / sleeve.h - ratio).abs() < 0.02, "{at}");
                assert!(sleeve.x >= 0.0 && sleeve.y >= 0.0 && right(sleeve) <= w + 0.5 && sleeve.y + sleeve.h <= bar + 0.5, "{at}");
                assert!(words.at.w >= 150.0 && words.at.h >= words.title, "{at}");
                let apart = right(sleeve) <= words.at.x + 0.5 || sleeve.y + sleeve.h <= words.at.y + 0.5;
                assert!(apart, "{at}");
            }
        }
    }
}

#[gpui::test]
fn another_cover_for_the_same_song_is_waited_for(cx: &mut TestAppContext) {
    let mut app = stage(cx, &PLAIN, &["Alpha"], MotionPref::Reduced, true);
    app.keys("f");
    app.covers(&[], 512, 512);
    app.until("read", |r| r.scene.covers() == 1);
    app.turns(600);
    let old = app.feed().get().song.cover.clone();
    app.adopt(library(&["Alpha"], 2, |_| cover_of("Another")));
    app.turns(100);
    assert!(Arc::ptr_eq(&old, &app.feed().get().song.cover), "the old one stays meanwhile");
    app.covers(&[], 512, 512);
    app.turn();
    let new = app.feed().get().song.cover.clone();
    assert!(!new.missing && !Arc::ptr_eq(&old, &new));
    assert_eq!(app.top(), Some((true, 1.0)));
}

#[gpui::test]
fn without_a_fade_the_new_sleeve_is_there_at_once(cx: &mut TestAppContext) {
    let mut app = stage(cx, &AT_ONCE, &["Alpha", "Bravo"], MotionPref::Full, true);
    app.queue_is(&["Alpha 2", "Bravo 1"], 0);
    app.plays(1, "Alpha 2", true, 0);
    app.keys("f");
    app.covers(&[], 512, 512);
    app.until("read ahead", |r| r.scene.covers() == 2);
    app.queue_is(&["Alpha 2", "Bravo 1"], 1);
    app.plays(2, "Bravo 1", true, 0);
    assert_eq!((app.title().as_str(), app.read(|r| r.scene.sleeves()), app.top()), ("Bravo 1", 1, Some((true, 1.0))));
}

#[gpui::test]
fn rows_arrive_in_the_same_song(cx: &mut TestAppContext) {
    let mut app = watch(cx, &PLAIN, MotionPref::Reduced, false);
    let before = app.feed().get().song.clone();
    assert!(before.rows.is_none());
    let mut rows = RowsBuilder::new(StreamSpec { rate: 8_000, channels: 1 });
    rows.feed(&(0..16_000).map(|i| (i as f32 * 0.3).sin() * 0.4).collect::<Vec<_>>());
    let rows = Arc::new(rows.finish().expect("rows"));
    let track = app.track("Alpha 2");
    app.app.root.update(app.app.cx, |r, cx| {
        r.give_rows(track, rows.clone());
        cx.notify();
    });
    app.turn();
    let after = app.feed().get().song.clone();
    assert!(Arc::ptr_eq(after.rows.as_ref().expect("they came"), &rows));
    assert!(!Arc::ptr_eq(&before, &after) && before.key == after.key && Arc::ptr_eq(&before.cover, &after.cover));
}

// -------------------------------------------------------------------- the picture

#[gpui::test]
fn it_shows_the_ordinary_ground_until_it_is_ready(cx: &mut TestAppContext) {
    let mut app = stage(cx, &PLAIN, &["Alpha"], MotionPref::Full, false);
    app.keys("f");
    app.turns(100);
    assert!(app.read(|r| r.scene.state() == Some(State::Waiting) && !r.scene_covers()), "nobody draws it yet");
    assert_eq!(app.read(|r| r.scene.seen().strength), 0.0);
    app.card = Some(Card::open());
    app.until("ready", |r| r.scene.state() == Some(State::Ready));
    let ready = Instant::now();
    app.turn();
    if ready.elapsed() < Duration::from_millis(200) {
        assert!(app.read(|r| !r.scene_covers()), "it comes over the ground");
    }
    app.until("whole", |r| r.scene_covers());
    assert!(ready.elapsed() > Duration::from_millis(250));
}

#[gpui::test]
fn a_scene_that_fails_leaves_the_sleeve_and_the_words(cx: &mut TestAppContext) {
    let mut app = stage(cx, &BROKEN, &["Alpha"], MotionPref::Full, true);
    app.card = Some(Card::open());
    app.keys("f");
    app.covers(&[], 512, 512);
    app.until("said", |r| r.scene.said().is_some());
    app.turns(500);
    assert_eq!(app.read(|r| r.scene.said().map(str::to_owned)).unwrap(), "no such shader");
    assert!(app.read(|r| !r.scene_covers() && r.scene.seen().strength == 0.0 && !r.scene.asked()));
    assert!(app.sleeve().w > 300.0);
    assert_eq!((app.words()[0].0.as_str(), app.top()), ("Alpha 2", Some((true, 1.0))));
    app.feed().stir();
    app.turns(100);
    assert_eq!(app.read(|r| r.scene.seen().reports), 1, "it is told once");
}

#[gpui::test]
fn a_software_renderer_draws_no_scene(cx: &mut TestAppContext) {
    let mut app = stage(cx, &PLAIN, &["Alpha"], MotionPref::Full, true);
    KIND.set(wgpu::DeviceType::Cpu);
    app.card = Some(Card::open());
    app.keys("f");
    app.covers(&[], 512, 512);
    app.until("said", |r| r.scene.said().is_some());
    app.turns(500);
    assert_eq!(app.read(|r| r.scene.said().map(str::to_owned)).unwrap(), "a software renderer draws no scene");
    assert!(app.read(|r| !r.scene_covers() && r.scene.seen().strength == 0.0 && !r.scene.asked()));
    assert!(app.sleeve().w > 300.0);
    assert_eq!((app.words()[0].0.as_str(), app.top(), app.pictures()), ("Alpha 2", Some((true, 1.0)), 0));
}

/// Before the picture the words stand on the ground of the theme.
#[gpui::test]
fn the_words_can_be_read_with_and_without_the_picture(cx: &mut TestAppContext) {
    FINISH.set(Finish::Flat);
    let mut app = stage(cx, &PLAIN, &["Alpha"], MotionPref::Full, false);
    let paper = Arc::new(super::finish::paper());
    let dark = crate::glass::hsla(paper.tokens.text_primary);
    app.app.root.update(app.app.cx, |r, _| r.set_theme(paper, Instant::now()));
    app.keys("f");
    app.turns(1_000);
    assert_eq!(app.read(|r| (r.scene.seen().strength, r.scene.seen().ink)), (0.0, Some(dark)));
    app.card = Some(Card::open());
    app.until("whole", |r| r.scene_covers());
    app.turn();
    assert_eq!(app.read(|r| r.scene.seen().ink), Some(gpui::white()));
}

#[gpui::test]
fn it_asks_for_frames_only_while_something_moves(cx: &mut TestAppContext) {
    let mut app = watch(cx, &PLAIN, MotionPref::Full, true);
    app.turns(400);
    let before = app.pictures();
    let start = Instant::now();
    while app.pictures() <= before + 3 {
        assert!(start.elapsed() < Duration::from_secs(10), "it stands still");
        app.turn();
    }
    assert!(app.read(|r| r.scene.asked()));

    // The pointer is taken along by a frame that is to come anyway.
    app.point((300.0, 300.0));
    let frames = app.frames();
    app.point((301.0, 300.0));
    assert_eq!(app.frames(), frames);
    app.until("followed", |r| r.scene.feed().unwrap().get().hand.is_some_and(|hand| hand.at[0] == 301.0));

    app.plays(2, "Alpha 2", false, 3_000);
    app.until("at rest", |r| !r.scene.asked());
    // The sleeve may still be on its way in, which asks for frames of its own.
    app.landed();
    app.turns(300);
    // The time after which the playbar may go looks at the window once more.
    app.cx.executor().advance_clock(Duration::from_secs(3));
    app.turn();
    let (frames, pictures) = (app.frames(), app.pictures());
    app.cx.executor().advance_clock(Duration::from_secs(10));
    app.cx.run_until_parked();
    let asked = app.cx.update(|window, cx| window.simulate_next_frame(cx));
    app.draw();
    assert_eq!((app.frames(), app.pictures(), asked), (frames, pictures, 0));

    app.plays(2, "Alpha 2", true, 3_000);
    app.until("moving", |r| r.scene.asked());
    app.cx.simulate_visibility_change(WindowVisibility::Hidden);
    app.turns(100);
    let frames = app.frames();
    app.cx.executor().advance_clock(Duration::from_secs(10));
    app.turn();
    assert!(app.frames() <= frames + 1 && app.read(|r| !r.scene_animating()));
    app.cx.simulate_visibility_change(WindowVisibility::Visible);
    app.until("moving again", |r| r.scene.asked());

    app.resize(420.0, 520.0);
    app.keys("?");
    app.turns(400);
    assert!(app.feed().get().layout.covered && app.read(|r| !r.scene.asked()));
    let pictures = app.pictures();
    app.turns(200);
    assert_eq!(app.pictures(), pictures);
}

#[gpui::test]
fn opened_while_paused_it_arrives_whole(cx: &mut TestAppContext) {
    let mut app = stage(cx, &PLAIN, &["Alpha", "Bravo"], MotionPref::Full, true);
    app.queue_is(&["Alpha 2", "Bravo 1"], 0);
    app.plays(1, "Alpha 2", false, 5_000);
    app.card = Some(Card::open());
    app.keys("f");
    app.covers(&[], 512, 512);
    app.until("ready", |r| r.scene.state() == Some(State::Ready));
    app.turns(1_000);
    assert!(app.read(|r| r.scene.seen().strength == 1.0 && r.scene_covers() && !r.scene.asked()));
    assert_eq!(app.top(), Some((true, 1.0)));
    // On a slow machine that may be too short for the next cover to have been read ahead.
    app.until("ready for the next", |r| r.scene.next_is_read());

    let before = app.read(|r| r.scene.seen().came_over);
    app.queue_is(&["Alpha 2", "Bravo 1"], 1);
    app.plays(2, "Bravo 1", false, 0);
    app.until("alone again", |r| r.scene.sleeves() == 1 && !r.scene.asked());
    assert_eq!(app.read(|r| r.scene.seen().came_over), before + 1, "one comes over the other");
}

#[gpui::test]
fn a_stir_from_a_thread_brings_a_frame(cx: &mut TestAppContext) {
    let mut app = watch(cx, &PLAIN, MotionPref::Full, true);
    app.plays(2, "Alpha 2", false, 3_000);
    app.landed();
    app.turns(700);
    assert!(app.read(|r| !r.scene.asked()));
    let (feed, pictures) = (app.feed(), app.pictures());
    std::thread::spawn(move || feed.stir()).join().unwrap();
    app.cx.run_until_parked();
    app.draw();
    assert_eq!(app.pictures(), pictures + 1);
    app.turns(200);
    assert_eq!(app.pictures(), pictures + 1);
    assert!(app.read(|r| !r.scene.asked()));
}

#[gpui::test]
fn reduced_motion_renews_it_once_a_second(cx: &mut TestAppContext) {
    let mut app = watch(cx, &PLAIN, MotionPref::Reduced, true);
    app.turns(100);
    let before = app.pictures();
    assert!(before >= 1);
    app.turns(8_100);
    let drawn = app.pictures() - before;
    assert!((7..=10).contains(&drawn), "{drawn} in 8 s");
    app.plays(2, "Alpha 2", false, 9_000);
    app.turns(200);
    let before = app.pictures();
    app.turns(2_500);
    assert_eq!(app.pictures(), before);
}

// -------------------------------------------------------------------- the picture alone

#[gpui::test]
fn a_new_picture_does_not_render_the_app(cx: &mut TestAppContext) {
    PACED.set(true);
    let mut app = watch(cx, &PLAIN, MotionPref::Full, true);
    app.leave_alone();
    assert!(app.rests());
    app.landed();
    app.turns(1_500);
    let (frames, pictures) = (app.frames(), app.pictures());
    app.turns(1_000);
    let (rendered, drawn) = (app.frames() - frames, app.pictures() - pictures);
    assert!(drawn > 10 && rendered <= 3, "{drawn} pictures, {rendered} renders");
    assert!(app.read(|r| !r.scene_animating()), "the playbar keeps its own time");

    // The player is elsewhere in the song, which moves nothing that the app paints.
    app.plays(2, "Alpha 2", true, 60_000);
    app.until("told", |r| r.scene.feed().unwrap().get().clock.position >= 59.0);
}

#[gpui::test]
fn on_a_battery_only_the_scene_slows_down(cx: &mut TestAppContext) {
    let held = Duration::from_micros(33_333);
    BATTERY.set(true);
    PACED.set(true);
    let mut app = watch(cx, &PLAIN, MotionPref::Full, true);
    if app.read(|r| r.flight_now().is_some()) {
        assert!(app.feed().get().every < held, "the way in is the app's own");
    }
    app.landed();
    app.until("slower", |r| r.scene.feed().unwrap().get().every == held);
    let step = app.read(|r| r.scene.slowed());

    // It goes on by itself, and is not taken for a slow machine. A display link may be 8 ms
    // early, so 60 is the most there can be, and at the full pace there are 100.
    let before = app.pictures();
    app.turns(1_500);
    let drawn = app.pictures() - before;
    assert!((5..=62).contains(&drawn), "{drawn} in 1.5 s");
    assert_eq!(app.read(|r| r.scene.slowed()), step);

    BATTERY.set(false);
    app.until("as fast as before", |r| r.scene.feed().unwrap().get().every < held);
    BATTERY.set(true);
    app.until("slower again", |r| r.scene.feed().unwrap().get().every == held);
}

#[gpui::test]
fn the_app_answers_through_what_is_cached(cx: &mut TestAppContext) {
    PACED.set(true);
    let mut app = watch(cx, &PLAIN, MotionPref::Full, true);
    app.leave_alone();
    assert!(app.rests());
    app.landed();
    app.turns(1_500);

    // The first move only brings the playbar back.
    app.point((300.0, 300.0));
    app.turn();
    assert!(!app.rests());
    app.turns(600);
    app.point((301.0, 300.0));
    app.until("followed", |r| r.scene.feed().unwrap().get().hand.is_some_and(|hand| hand.at[0] == 301.0));

    // A hint comes over a control that is pointed at.
    let play = app.middle_of(Part::Play);
    app.point(play);
    app.until("hinted", |r| r.hints.visible(Instant::now()).is_some());

    let At { x, y, w, h } = app.sleeve();
    app.click((x + w / 2.0, y + h / 2.0));
    app.turn();
    assert_eq!(app.sent(), ["toggle"]);

    app.plays(3, "Alpha 3", true, 0);
    app.until("the next song", |r| r.scene.title() == Some("Alpha 3"));

    let frames = app.frames();
    app.keys("q");
    app.turn();
    assert!(app.read(|r| r.browse.queue_open) && app.frames() > frames);
    app.keys("q");
    app.turns(300);

    let frames = app.frames();
    app.keys("tab");
    app.turn();
    assert!(app.frames() > frames);

    app.resize(900.0, 600.0);
    app.turn();
    assert_eq!(app.feed().get().layout.size, [900.0, 600.0]);

    app.keys("f");
    app.turn();
    assert!(app.read(|r| !r.scene_on()));
}

// -------------------------------------------------------------------- the words

#[gpui::test]
fn title_and_bar_never_share_the_window(cx: &mut TestAppContext) {
    let mut app = watch(cx, &RESTING, MotionPref::Full, false);
    app.turns(50);
    assert!(app.words().is_empty() && app.feed().get().layout.words == At::default());
    app.leave_alone();
    app.until("whole", |r| r.scene.seen().words().iter().any(|(_, _, much)| *much == 1.0));
    assert!(app.feed().get().layout.words.w > 0.0);
    app.point((300.0, 300.0));
    app.turn();
    assert!(app.words().is_empty());
    app.turns(300);
    assert!(!app.read(|r| r.scene.seen().both));
}

#[gpui::test]
fn with_little_motion_the_words_are_whole_when_the_bar_has_gone(cx: &mut TestAppContext) {
    let mut app = watch(cx, &RESTING, MotionPref::Reduced, false);
    app.leave_alone();
    assert!(app.rests());
    assert_eq!(app.words().iter().map(|w| w.2).collect::<Vec<_>>(), [1.0]);
    assert!(!app.read(|r| r.scene.seen().both));
}

#[gpui::test]
fn words_make_way_for_an_open_sheet(cx: &mut TestAppContext) {
    for (scene, centred) in [(&UNDER, true), (&BESIDE, false)] {
        for finish in [Finish::Glass, Finish::Flat] {
            FINISH.set(finish);
            let mut app = stage(cx, scene, &[LONG], MotionPref::Full, false);
            app.keys("f");
            for size in [(1100.0, 460.0), (900.0, 600.0), WIDE] {
                app.resize(size.0, size.1);
                app.turns(200);
                let (first, sleeve) = (app.words(), app.sleeve());
                app.keys("q");
                app.turns(300);
                let sheet = app.sheet();
                assert!(size != WIDE || !app.words().is_empty(), "there is room beside it");
                for (title, at, much) in app.words() {
                    assert_eq!(much, 1.0);
                    let clear = right(at) + 16.0 <= sheet.x + 0.01 || at.y + at.h + 16.0 <= sheet.y || at.y >= sheet.y + sheet.h + 16.0;
                    assert!(clear, "{title} at {at:?} and the sheet at {sheet:?} in {size:?}");
                    if centred {
                        assert!((at.x * 2.0 + at.w - size.0).abs() < 1.0, "{at:?} is in the middle of {size:?}");
                    }
                }
                assert_eq!(app.sleeve(), sleeve);
                app.keys("q");
                app.turns(300);
                assert_eq!((app.words(), app.sleeve()), (first, sleeve), "all is back in {size:?}");
            }
        }
    }
}

#[gpui::test]
fn the_queue_never_covers_the_title(cx: &mut TestAppContext) {
    let mut app = stage(cx, &phlow_scenes::painted_wall::SCENE, &[LONG], MotionPref::Full, false);
    app.keys("f");
    for (w, h) in [(1100.0, 460.0), (794.0, 1000.0), WIDE] {
        app.resize(w, h);
        app.turns(800);
        assert!(!app.words().is_empty(), "no words in {w} x {h}");
        app.keys("q");
        app.turns(800);
        let sheet = app.sheet();
        for (title, at, _) in app.words() {
            let apart = right(at) <= sheet.x || at.x >= sheet.x + sheet.w || at.y + at.h <= sheet.y || at.y >= sheet.y + sheet.h;
            assert!(apart, "{title} at {at:?} and the sheet at {sheet:?} in {w} x {h}");
        }
        app.keys("q");
        app.turns(800);
    }
}

// -------------------------------------------------------------------- the window

#[gpui::test]
fn leaving_frees_everything(cx: &mut TestAppContext) {
    let mut app = watch(cx, &PLAIN, MotionPref::Full, false);
    let feed = Arc::downgrade(&app.feed());
    // One that has not left home yet is there at once.
    app.turns(100);
    app.keys("f");
    assert!(app.read(|r| !r.scene.empty() && !r.scene_on()), "it goes with its sleeve");
    app.until("gone", |r| r.scene.empty());
    assert!(feed.upgrade().is_none());

    app.keys("f");
    app.turn();
    let feed = Arc::downgrade(&app.feed());
    app.choose(ListeningStyle::Overtones);
    app.turn();
    assert!(app.read(|r| r.overtones_on() && r.scene.empty()) && feed.upgrade().is_none());

    app.choose(ListeningStyle::PaintedWall);
    app.turn();
    let feed = Arc::downgrade(&app.feed());
    drop(app);
    cx.run_until_parked();
    assert!(feed.upgrade().is_none(), "nothing is left of a window that was closed");
}

/// The sleeve's own view does not bring a flight up to date, so the change itself has to end it.
#[gpui::test]
fn a_scene_on_its_way_out_ends_when_another_view_opens(cx: &mut TestAppContext) {
    let mut app = stage(cx, &PLAIN, &["Alpha", "Bravo"], MotionPref::Full, true);
    app.covers(&[], 512, 512);
    for (from, to) in [
        (ListeningStyle::StillWater, ListeningStyle::Sleeve),
        (ListeningStyle::PaintedWall, ListeningStyle::Sleeve),
        (ListeningStyle::PaintedWall, ListeningStyle::Overtones),
    ] {
        app.choose(from);
        app.keys("f");
        app.until("landed", |r| r.scene_on() && r.flight_now().is_none());
        let feed = Arc::downgrade(&app.feed());
        app.keys("f");
        app.turn();
        assert!(app.read(|r| r.scene_leaves()), "{from:?} is on its way out");
        app.choose(to);
        app.keys("f");
        app.turn();
        assert!(app.read(|r| r.listening() && r.scene.empty()), "{from:?} to {to:?}");
        assert!(feed.upgrade().is_none());
        assert_eq!(app.read(|r| r.bar_cover(Instant::now())), 1.0);
        app.keys("f");
        app.turn();
    }
}

/// How far apart two places are at most, in any of their numbers.
fn apart(a: Rect, b: Rect) -> f32 {
    [a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h].into_iter().map(f32::abs).fold(0.0, f32::max)
}

#[gpui::test]
fn the_sleeve_comes_from_the_open_record_and_goes_back(cx: &mut TestAppContext) {
    let mut app = stage(cx, &PLAIN, &["Alpha", "Bravo"], MotionPref::Full, true);
    app.covers(&[], 512, 512);
    let front = |r: &PhlowRoot| {
        let pose = &r.stack.pose;
        let s = pose.sleeves.iter().find(|s| Some(s.slot) == pose.nearest).unwrap();
        Rect { x: s.x, y: s.y, w: s.size, h: s.height }
    };
    let home = app.read(front);
    // The way begins with the key, so its time is counted from there.
    let start = Instant::now();
    app.keys("f");
    let first = app.read(|r| r.scene.seen().set_out).expect("it is on its way");
    assert!(apart(first, home) < 1.0, "{first:?} starts at {home:?}");
    assert_eq!((app.top(), app.read(|r| r.bar_cover(Instant::now()))), (Some((true, 1.0)), 1.0));
    let place = app.sleeve();
    let place = Rect { x: place.x, y: place.y, w: place.w, h: place.h };
    let mut last = apart(first, place);
    while let Some(at) = { app.turn(); app.read(|r| r.scene.seen().on_its_way) } {
        let left = apart(at, place);
        assert!(left <= last + 0.01, "it goes straight there");
        last = left;
    }
    assert!((0.7..1.5).contains(&start.elapsed().as_secs_f32()), "{:?}", start.elapsed());
    assert!(last < 3.0, "and settles softly: {last} were left");

    // Half-way back it turns round where it is.
    app.keys("f");
    assert!(app.read(|r| !r.scene_on() && r.front_away().is_some()), "the stack leaves its cover to it");
    app.turns(60);
    let before = app.read(|r| r.scene.seen().on_its_way).unwrap();
    app.keys("f");
    let after = app.read(|r| r.scene.seen().on_its_way).unwrap();
    // One frame of the way there at most, which begins quickly.
    assert!(app.read(|r| r.scene_on()) && apart(before, after) < 0.35 * apart(home, place), "{before:?} to {after:?}");
    app.turns(1_600);
    assert!(app.read(|r| r.scene.seen().on_its_way.is_none() && r.scene_on()));

    app.keys("f");
    app.until("gone", |r| r.scene.empty());
    assert!(app.read(|r| r.front_away().is_none()) && apart(app.read(front), home) < 0.01);
}

/// Looks at the sleeve once a frame: only a spring may move it.
#[derive(Default)]
struct Steady(Option<([f32; 5], [f32; 5], Instant)>);

impl Steady {
    fn look(&mut self, app: &mut Stage, what: &str) {
        let new = app.read(|r| r.flight_now());
        if let (Some((place, speed, when)), Some((at, fast, now))) = (self.0, new) {
            let passed = (now - when).as_secs_f32();
            // The longest way across the window, with some to spare.
            let far = 2_000.0;
            for i in 0..5 {
                let much = (18.0 * speed[i].abs().max(fast[i].abs()) + 81.0 * far) * passed;
                let changed = (fast[i] - speed[i]).abs();
                assert!(changed <= much + 1.0, "{what}: number {i} went from {} to {} a second in {passed} s", speed[i], fast[i]);
                let went = (at[i] - place[i]).abs();
                assert!(went <= (speed[i].abs() + much) * passed + 0.6, "{what}: number {i} went {went} in {passed} s");
            }
        }
        self.0 = new;
    }
}

#[gpui::test]
fn it_turns_round_without_a_jump(cx: &mut TestAppContext) {
    let mut app = stage(cx, &PLAIN, &["Alpha", "Bravo"], MotionPref::Full, true);
    app.covers(&[], 512, 512);
    for share in [0.1, 0.5, 0.9] {
        let mut steady = Steady::default();
        app.keys("f");
        steady.look(&mut app, "it opens");
        while app.read(|r| r.flight_now().is_some_and(|(at, ..)| at[4] < 1000.0 * share)) {
            app.turn();
            steady.look(&mut app, "it opens");
        }
        app.keys("f");
        assert!(app.read(|r| !r.scene_on() && r.flight_now().is_some()), "it turns at {share}");
        while app.read(|r| !r.scene.empty()) {
            steady.look(&mut app, "it goes back");
            app.turn();
        }
        assert_eq!(app.read(|r| (r.front_away(), r.bar_cover(Instant::now()))), (None, 1.0));
    }
}

/// The record that it comes from is not the one that plays any more.
#[gpui::test]
fn another_record_on_the_way_sends_it_to_the_playbar(cx: &mut TestAppContext) {
    let mut app = stage(cx, &PLAIN, &["Alpha", "Bravo"], MotionPref::Full, true);
    app.covers(&[], 512, 512);
    app.queue_is(&["Alpha 2", "Bravo 1"], 0);
    app.plays(1, "Alpha 2", true, 0);
    app.keys("f");
    app.turns(1_600);
    app.keys("f");
    let mut steady = Steady::default();
    steady.look(&mut app, "it leaves");
    app.turns(100);
    steady.look(&mut app, "it leaves");
    assert!(app.read(|r| r.front_away().is_some() && r.bar_cover(Instant::now()) == 1.0));
    app.queue_is(&["Alpha 2", "Bravo 1"], 1);
    app.plays(2, "Bravo 1", true, 0);
    app.turn();
    assert_eq!(app.read(|r| (r.front_away(), r.bar_cover(Instant::now()))), (None, 0.0), "the stack has its cover again");
    let mut last = None;
    while app.read(|r| !r.scene.empty()) {
        steady.look(&mut app, "it goes to the playbar");
        last = app.read(|r| r.scene.seen().on_its_way);
        app.turn();
    }
    let small = app.read(|r| r.deck_parts(&r.frame_now(r.last_size.0, r.last_size.1)).thumb);
    assert!(apart(last.unwrap(), small) < 3.0, "{last:?} ends at {small:?}");
    assert_eq!(app.read(|r| r.bar_cover(Instant::now())), 1.0);
}

/// Little motion is switched on while it is on its way.
#[gpui::test]
fn little_motion_ends_the_way(cx: &mut TestAppContext) {
    let mut app = stage(cx, &PLAIN, &["Alpha"], MotionPref::Full, true);
    app.covers(&[], 512, 512);
    let little = |app: &mut Stage, motion| {
        app.app.root.update(app.app.cx, |r, cx| {
            r.motion = motion;
            r.motion_changed(Instant::now());
            cx.notify();
        });
    };
    app.keys("f");
    app.turns(60);
    assert!(app.read(|r| r.flight_now().is_some()));
    little(&mut app, MotionPref::Reduced);
    app.turn();
    assert!(app.read(|r| r.scene_on() && r.flight_now().is_none() && r.scene.seen().on_its_way.is_none()));
    little(&mut app, MotionPref::Full);
    app.keys("f");
    app.turns(60);
    assert!(app.read(|r| r.flight_now().is_some() && !r.scene.empty()));
    little(&mut app, MotionPref::Reduced);
    assert!(app.read(|r| r.scene.empty() && r.front_away().is_none()));
}

#[gpui::test]
fn from_anywhere_else_it_comes_from_the_playbar(cx: &mut TestAppContext) {
    let mut app = stage(cx, &PLAIN, &["Alpha", "Bravo"], MotionPref::Full, true);
    app.covers(&[], 512, 512);
    // Another record plays than the one that is open.
    app.queue_is(&["Bravo 1"], 0);
    app.plays(1, "Bravo 1", true, 0);
    app.turns(50);
    let small = app.read(|r| r.deck_parts(&r.frame_now(r.last_size.0, r.last_size.1)).thumb);
    app.keys("f");
    let first = app.read(|r| r.scene.seen().set_out).expect("it is on its way");
    assert!(apart(first, small) < 1.0, "{first:?} starts at {small:?}");
    assert_eq!(app.read(|r| (r.bar_cover(Instant::now()), r.front_away())), (0.0, None), "one cover, not two");
    app.turns(1_700);
    assert_eq!(app.read(|r| r.bar_cover(Instant::now())), 1.0);
    app.keys("f");
    assert_eq!(app.read(|r| r.bar_cover(Instant::now())), 0.0);
    app.until("gone", |r| r.scene.empty());
    assert_eq!(app.read(|r| r.bar_cover(Instant::now())), 1.0);
}

#[gpui::test]
fn with_little_motion_nothing_flies(cx: &mut TestAppContext) {
    let mut app = watch(cx, &PLAIN, MotionPref::Reduced, true);
    let sleeve = app.sleeve();
    app.keys("f");
    let start = Instant::now();
    while app.read(|r| !r.scene.empty()) {
        assert!(app.read(|r| r.scene.seen().on_its_way.is_none() && r.bar_cover(Instant::now()) == 1.0));
        assert_eq!(app.sleeve(), sleeve);
        app.turn();
    }
    assert!(start.elapsed() < Duration::from_millis(600), "it took {:?}", start.elapsed());
}

/// Only the sheet's own glass is under its text, and that is not to be seen through.
#[gpui::test]
fn the_queue_leaves_the_cover_in_full_light(cx: &mut TestAppContext) {
    let mut app = watch(cx, &PLAIN, MotionPref::Reduced, false);
    app.keys("q");
    assert!(app.read(|r| r.queue_veil().is_none() && r.theme.tokens.room_substrate.a == 1.0));
    app.choose(ListeningStyle::Sleeve);
    app.turn();
    assert!(app.read(|r| r.queue_veil().is_some()));
}

#[gpui::test]
fn the_bar_does_not_move_the_sleeve(cx: &mut TestAppContext) {
    let mut app = watch(cx, &PLAIN, MotionPref::Reduced, false);
    app.turn();
    let up = app.feed().get().layout;
    assert!(up.awake);
    app.leave_alone();
    let away = app.feed().get().layout;
    assert_eq!((away.sleeve, away.bar, away.awake), (up.sleeve, up.bar, false));
    app.point((300.0, 300.0));
    app.turn();
    assert_eq!(app.feed().get().layout, up);
}

#[gpui::test]
fn the_scene_hears_once_that_the_bar_went_or_came(cx: &mut TestAppContext) {
    let mut app = watch(cx, &HEARS_PRESSES, MotionPref::Full, false);
    app.landed();
    app.turns(300);
    for awake in [false, true] {
        let before = app.feed().get();
        if awake { app.point((300.0, 300.0)) } else { app.leave_alone() }
        app.turn();
        let after = app.feed().get();
        assert!(before.layout.awake != awake && after.layout.awake == awake);
        app.turns(700);
        assert!(Arc::ptr_eq(&after, &app.feed().get()), "nothing more is new");
    }
}

#[test]
fn nothing_stands_under_the_strip_that_moves_a_window() {
    use super::super::listening::inside::under_a_strip;
    use crate::layout::{frame_over, size_class};
    use crate::ribbon::{foot, place};
    for scene in [&PLAIN, &HIGH, &phlow_scenes::still_water::SCENE, &phlow_scenes::painted_wall::SCENE] {
        for (w, h) in [(320.0, 400.0), (320.0, 440.0), (420.0, 520.0), (794.0, 460.0), WIDE, (3840.0, 2160.0)] {
            // The top of the drawn playbar, and of the other one.
            let bars = [place(&frame_over(w, h, foot(size_class(w)))).top, frame(w, h).player_top];
            for (bar, ratio) in bars.into_iter().flat_map(|bar| [0.25, 1.0, 4.0].map(|ratio| (bar, ratio))) {
                let space = Space { size: [w, h], bar, ratio };
                let own = (scene.place)(&space);
                assert_eq!(under_a_strip(0.0, scene, &space).sleeve, own.sleeve, "without one nothing changes");
                let Place { sleeve, words } = under_a_strip(32.0, scene, &space);
                assert!(sleeve.y >= 32.0 && words.at.y >= sleeve.y, "{sleeve:?} in {w} x {h}");
                assert!(sleeve.y + sleeve.h <= space.bar + 0.5, "{sleeve:?} in {w} x {h}");
                // Words that only show at rest may stand where the bar was.
                let low = if words.resting { h } else { space.bar };
                assert!(words.at.y + words.at.h <= low + 0.5, "{:?} in {w} x {h}", words.at);
            }
        }
    }
}

/// On a Mac the strip lies over the artwork and takes the clicks.
#[gpui::test]
fn the_top_of_the_sleeve_hears_a_click(cx: &mut TestAppContext) {
    let mut app = watch(cx, &HIGH, MotionPref::Reduced, false);
    app.resize(320.0, 440.0);
    app.turn();
    let sleeve = app.sleeve();
    assert!(sleeve.y >= crate::layout::DRAG_HEIGHT);
    app.click((sleeve.x + 4.0, sleeve.y + 2.0));
    assert_eq!(app.sent(), ["toggle"]);
}

#[gpui::test]
fn presses_go_where_they_belong(cx: &mut TestAppContext) {
    for (scene, button) in [(&PLAIN, true), (&OWN_PRESSES, false)] {
        let mut app = watch(cx, scene, MotionPref::Reduced, false);
        app.turn();
        let sleeve = app.sleeve();
        let on = (sleeve.x + sleeve.w / 2.0, sleeve.y + sleeve.h / 2.0);
        let off = (sleeve.x / 2.0, on.1);
        let pressed = |app: &mut Stage<'_>| app.feed().get().press.map(|press| press.at);
        app.click(on);
        app.turn();
        assert_eq!(app.sent(), if button { vec!["toggle"] } else { vec![] });
        assert_eq!(pressed(&mut app), (!button).then_some([on.0, on.1]));
        app.click(off);
        app.turn();
        assert_eq!((app.sent(), pressed(&mut app)), (vec![], Some([off.0, off.1])));

        let near = (off.0 + 9.0, off.1);
        app.leave_alone();
        assert!(app.rests());
        app.click(near);
        app.turn();
        assert!(!app.rests());
        assert_eq!((app.sent(), pressed(&mut app)), (vec![], Some([off.0, off.1])), "it only wakes");
        app.keys("q");
        app.turn();
        // Each of them only closes it.
        app.click(on);
        app.keys("q");
        app.click(near);
        app.turn();
        assert_eq!((app.sent(), pressed(&mut app)), (vec![], Some([off.0, off.1])), "not under the queue");
    }
}

/// What is behind the sleeve is seen for as long as it flies, and no longer.
#[gpui::test]
fn the_scene_knows_when_the_sleeve_is_in_its_place(cx: &mut TestAppContext) {
    let mut app = watch(cx, &PLAIN, MotionPref::Full, true);
    app.until("under way", |r| r.flight_now().is_some());
    assert!(app.feed().get().layout.there < 1.0);
    app.landed();
    app.turn();
    assert_eq!(app.feed().get().layout.there, 1.0);
    let feed = app.feed();
    app.keys("f");
    app.turn();
    app.turn();
    assert!(app.read(|r| r.scene_leaves()) && feed.get().layout.there < 1.0);
}

#[gpui::test]
fn a_pointer_it_does_not_follow_wakes_nothing(cx: &mut TestAppContext) {
    for (scene, follows) in [(&HEARS_PRESSES, false), (&PLAIN, true)] {
        let mut app = watch(cx, scene, MotionPref::Full, true);
        app.plays(2, "Alpha 2", false, 3_000);
        app.landed();
        app.turns(700);
        let pictures = app.pictures();
        for x in 0..20 {
            app.point((200.0 + x as f32, 300.0));
            app.turn();
        }
        assert_eq!(app.pictures() > pictures, follows);
        assert_eq!(app.feed().get().hand.is_some(), follows);
    }
}

#[gpui::test]
fn it_draws_in_every_window(cx: &mut TestAppContext) {
    for finish in [Finish::Glass, Finish::Flat] {
        for (cover, paper) in [(None, false), (Some((128, 512)), true), (Some((512, 128)), false)] {
            FINISH.set(finish);
            let mut app = stage(cx, &PLAIN, &["Alpha"], MotionPref::Reduced, cover.is_some());
            if paper {
                app.app.root.update(app.app.cx, |r, _| r.set_theme(Arc::new(super::finish::paper()), Instant::now()));
            }
            app.keys("f");
            if let Some((w, h)) = cover {
                app.covers(&[], w, h);
            }
            for (w, h) in [(320.0, 400.0), (420.0, 880.0), (900.0, 600.0), WIDE, (3840.0, 2160.0)] {
                app.resize(w, h);
                app.turn();
                let (sleeve, bar) = (app.sleeve(), app.bar());
                assert_eq!(app.top(), Some((cover.is_some(), 1.0)));
                if let Some((wide, high)) = cover {
                    assert!((sleeve.w / sleeve.h / (wide as f32 / high as f32) - 1.0).abs() < 0.05, "{sleeve:?}");
                }
                for at in app.words().iter().map(|(_, at, _)| *at).chain([sleeve]) {
                    assert!(at.x >= 0.0 && at.y >= 0.0 && right(at) <= w && at.y + at.h <= bar, "{at:?} in {w} x {h}, bar {bar}");
                }
                assert!(w < 400.0 || !app.words().is_empty(), "no words in {w} x {h}");
            }
        }
    }
}

#[gpui::test]
fn v_goes_from_line_by_line_into_a_scene_and_the_way_back_stays_behind(cx: &mut TestAppContext) {
    let mut app = watch(cx, &PLAIN, MotionPref::Full, false);
    app.choose(ListeningStyle::LineByLine);
    app.turn();
    app.plays(2, "Alpha 2", false, 9_000);
    // What a drag over the lines does, without waiting for them.
    let jump = |app: &mut Stage<'_>| {
        let root = app.app.root.clone();
        app.app.cx.update(|_, cx| {
            root.update(cx, |r, cx| {
                r.remember_moment(Instant::now(), cx);
                r.step_seek(|_, _| 40_000, cx);
            })
        });
        app.wait(100);
    };
    let _ = app.sent();
    jump(&mut app);
    app.keys("b");
    app.wait(100);
    assert_eq!(app.sent(), ["seek 2 40000", "seek 2 9000"]);

    jump(&mut app);
    let _ = app.sent();
    app.keys("v");
    app.turn();
    assert!(app.read(|r| r.scene_on() && r.listening_style() == ListeningStyle::StillWater));
    assert!(app.read(|r| r.flight_now().is_none() && r.bar_cover(Instant::now()) == 1.0), "nothing glides between views");
    app.keys("b");
    app.wait(100);
    assert!(app.sent().is_empty(), "a scene has no way back");

    // Round to Line by Line again.
    for _ in 0..4 {
        app.keys("v");
        app.turn();
    }
    assert!(app.read(|r| r.line_by_line_on() && r.scene.empty() && r.flight_now().is_none()));
    app.keys("b");
    app.wait(100);
    assert!(app.sent().is_empty(), "the way back went with the view that it was made in");
}

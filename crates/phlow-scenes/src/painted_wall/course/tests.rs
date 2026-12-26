use std::collections::HashMap;

use super::super::strokes::{Plan, Wall};
use super::*;
use crate::Cover;

impl Course {
    /// For the tests of the scene: the strokes of one picture, in shares of the wall.
    pub(in crate::painted_wall) fn in_one_picture(&self) -> f32 {
        self.limit
    }
}

fn cover() -> Arc<Cover> {
    Arc::new(Cover {
        ratio: 1.0,
        grid: Vec::new(),
        picture: None,
        missing: false,
    })
}

fn stroke(n: usize, start: f32, lasts: f32, size: f32) -> Stroke {
    Stroke {
        from: [0.0; 2],
        to: [1.3 * size, 0.0],
        bend: 0.0,
        width: 0.5 * size,
        dry: 0.0,
        body: 1.0,
        a: [0.5; 3],
        band: 0.0,
        b: [0.5; 3],
        seed: n as f32,
        start,
        lasts,
        knife: 0.0,
        veil: 1.0,
    }
}

/// The key of a song that is much longer than the others.
const LONG: u64 = 99;

/// A song of 240 s, measured or not, with a ground of 80 broad strokes.
fn song(key: u64, record: &str, cover: &Arc<Cover>, measured: bool) -> Prepared {
    let some = |n: usize| 0.4 + (n * 7 + key as usize) as f32 % 10.0 / 12.0;
    let count = match (measured, key) {
        (false, _) => 0,
        // Two hours.
        (_, LONG) => 8400,
        _ => 280,
    };
    let strokes = (0..count)
        .map(|n| {
            stroke(
                n,
                0.3 + n as f32 * 0.85,
                1.5 + (n % 9) as f32 * 0.5,
                some(n),
            )
        })
        .collect();
    Prepared {
        key,
        record: record.into(),
        cover: cover.clone(),
        wall: Wall {
            w: 2.7,
            h: 1.7,
            cy: 0.4,
            sw: 1.0,
            sh: 1.0,
        },
        base: [0.2; 3],
        floor: [0.1; 3],
        ground: (0..80)
            .map(|n| stroke(n, -100.0 + n as f32 * 0.01, 1.0, 1.0))
            .collect(),
        plan: Plan {
            strokes,
            calm: 0.25,
        },
    }
}

/// A layer: whose, of which set, which stroke, from and to.
type Layer = (u64, Set, usize, f32, f32);

/// What is on a sheet. A scrape leaves no layer, only a ghost.
#[derive(Clone, Default, PartialEq, Debug)]
struct Sheet {
    layers: Vec<Layer>,
    ghosts: usize,
    baked: bool,
}

struct Rig {
    course: Course,
    shared: bool,
    sheets: HashMap<usize, Sheet>,
    song: Arc<Prepared>,
    at: f64,
    dt: f32,
    playing: bool,
    still: bool,
    view: View,
    acts: Vec<Act>,
}

impl Rig {
    fn new(song: Prepared, shared: bool) -> Self {
        let view = View {
            live: 0,
            next: None,
            clocks: [0.0; 2],
            calm: 0.0,
        };
        Self {
            course: Course::new(shared, 1.0),
            shared,
            sheets: HashMap::new(),
            song: Arc::new(song),
            at: 0.0,
            dt: 1.0 / 60.0,
            playing: true,
            still: false,
            view,
            acts: Vec::new(),
        }
    }

    /// Painted up to `at`, as the build thread leaves it.
    fn begun(song: Prepared, at: f64, shared: bool) -> Self {
        let mut rig = Self::new(song, shared);
        rig.at = at;
        for _ in 0..400 {
            rig.picture();
            if !rig.course.moves() {
                return rig;
            }
        }
        panic!("the beginning does not end");
    }

    /// One picture at `at`, with every rule that holds for all of them.
    fn picture(&mut self) -> View {
        self.acts.clear();
        let moment = Moment {
            song: &self.song,
            at: self.at,
            dt: self.dt,
            playing: self.playing,
            still: self.still,
        };
        let before = std::mem::replace(&mut self.view, self.course.step(&moment, &mut self.acts));
        let (mut makes, mut passes, mut lays) = (0, 0, 0);
        let kept = self.sheets.len();
        let limit = self.course.limit;
        assert!(self.shared || limit == 1.0);
        for act in &self.acts {
            match act {
                Act::Make(n) => {
                    makes += 1;
                    assert!(
                        self.sheets.insert(*n, Sheet::default()).is_none(),
                        "{n} is there already"
                    );
                }
                Act::Free(n) => assert!(self.sheets.remove(n).is_some()),
                Act::Clear { sheet, .. } => {
                    passes += 1;
                    *self.sheets.get_mut(sheet).unwrap() = Sheet::default();
                }
                Act::Carry { from, to, scrape } => {
                    passes += 1;
                    assert_ne!(from, to);
                    let mut sheet = self.sheets[from].clone();
                    if scrape.is_some() {
                        sheet = Sheet {
                            ghosts: sheet.ghosts + 1,
                            ..Sheet::default()
                        };
                    }
                    assert!(self.sheets.insert(*to, sheet).is_some());
                }
                Act::Bake {
                    from,
                    to,
                    go,
                    blade,
                    clocks,
                } => {
                    passes += 1;
                    // What was on screen, as it was.
                    assert_eq!(before.live, from[0]);
                    assert_eq!(before.next, Some((from[1], *go, *blade)));
                    assert_eq!(before.clocks, *clocks);
                    assert!(from[0] != from[1] && !from.contains(to));
                    let sheet = Sheet {
                        baked: true,
                        ..self.sheets[&from[1]].clone()
                    };
                    assert!(self.sheets.insert(*to, sheet).is_some());
                }
                Act::Lay {
                    sheet,
                    of,
                    set,
                    strokes,
                    from,
                    to,
                } => {
                    let all = if *set == Set::Ground {
                        &of.ground
                    } else {
                        &of.plan.strokes
                    };
                    let laid = &all[strokes.clone()];
                    assert!(!laid.is_empty());
                    lays += 1;
                    if *set == Set::Ground || to - from > BEHIND {
                        let area: f32 = laid.iter().map(|s| s.area(&of.wall)).sum();
                        assert!(
                            area <= limit || laid.len() == 1,
                            "{area} walls in one picture"
                        );
                    }
                    let sheet = self.sheets.get_mut(sheet).unwrap();
                    for n in strokes
                        .clone()
                        .filter(|&n| all[n].share(*to) > all[n].share(*from))
                    {
                        sheet.layers.push((of.key, *set, n, *from, *to));
                    }
                }
            }
        }
        assert!(
            makes == 0 || passes + lays == 0,
            "sheets and paint in one picture"
        );
        assert!(
            passes + lays <= 1,
            "{passes} passes and {lays} sets of strokes in one picture"
        );
        // The card still holds those that this picture gives back.
        assert!(kept + makes <= 4, "{kept} sheets and {makes} new ones");
        assert!(self.sheets.contains_key(&self.view.live));
        if let Some((next, go, _)) = self.view.next {
            assert!(
                next != self.view.live
                    && self.sheets.contains_key(&next)
                    && (0.0..=1.0).contains(&go)
            );
        }
        self.view
    }

    /// Plays on by one picture.
    fn on(&mut self) -> View {
        if self.playing {
            self.at += f64::from(self.dt);
        }
        self.picture()
    }

    fn play(&mut self, seconds: f32) {
        for _ in 0..(seconds / self.dt).round() as usize {
            self.on();
        }
    }

    fn change(&mut self, song: Prepared, at: f64) {
        (self.song, self.at) = (Arc::new(song), at);
    }

    /// Pictures until nothing is under way, at most ten seconds.
    fn settle(&mut self) {
        for _ in 0..(10.0 / self.dt) as usize {
            self.on();
            if self.view.next.is_none()
                && self.sheets.len() == self.course.kept()
                && self.course.next.is_none()
            {
                return;
            }
        }
        panic!("it never settles");
    }

    fn live(&self) -> &Sheet {
        &self.sheets[&self.view.live]
    }

    /// `live` holds the whole ground if `ground`, this song up to `at`, all of it once, and
    /// nothing else. At most one layer of paint may be missing at the end.
    fn whole(&self, ground: bool) {
        let mut down: HashMap<(Set, usize), Vec<[f32; 2]>> = HashMap::new();
        for &(key, set, n, from, to) in &self.live().layers {
            assert_eq!(key, self.song.key, "paint of another song");
            down.entry((set, n)).or_default().push([from, to]);
        }
        let grounds = down.keys().filter(|(set, _)| *set == Set::Ground).count();
        assert_eq!(grounds, if ground { self.song.ground.len() } else { 0 });
        assert!(
            down.iter()
                .all(|((set, _), spans)| *set == Set::Song || spans.len() == 1)
        );
        let at = self.at as f32;
        // How much lies over each stroke that has begun.
        let mut over = 0.0;
        for (n, s) in self.song.plan.strokes.iter().enumerate().rev() {
            let above = over;
            if s.start < at {
                over += s.area(&self.song.wall);
            }
            let Some(spans) = down.get(&(Set::Song, n)) else {
                assert!(
                    s.start >= at - 0.05 || above >= COATS - 0.01,
                    "stroke {n} is missing at {at}"
                );
                continue;
            };
            assert!(spans[0][0] <= s.start, "stroke {n} began late: {spans:?}");
            assert!(
                spans.windows(2).all(|w| w[0][1] == w[1][0]),
                "stroke {n}: {spans:?}"
            );
            let last = spans.last().unwrap()[1];
            assert!(
                last <= at && last >= (s.start + s.lasts).min(at) - 0.05,
                "stroke {n} ends at {last}"
            );
        }
    }
}

#[test]
fn no_picture_does_too_much() {
    // `picture` checks the limit each time.
    for shared in [false, true] {
        let c = cover();
        let mut rig = Rig::new(song(1, "a", &c, true), shared);
        rig.play(2.0);
        rig.course.reshape();
        rig.play(4.0);
        rig.course.shrink();
        rig.play(1.0);
        rig.whole(true);
        rig.change(song(2, "a", &c, true), 0.0);
        rig.play(7.0);
        rig.whole(false);
        rig.change(song(3, "b", &cover(), true), 0.0);
        rig.play(7.0);
        rig.whole(true);
        rig.at += 200.0;
        rig.play(8.0);
        rig.whole(true);
        rig.at -= 200.0;
        rig.play(4.0);
        rig.whole(true);
        for key in 10..20 {
            rig.change(
                song(key, if key % 3 == 0 { "c" } else { "d" }, &c, true),
                0.0,
            );
            rig.play(0.2);
        }
        rig.settle();
        rig.whole(rig.live().ghosts == 0);
    }
}

#[test]
fn each_stroke_is_laid_whole_and_once() {
    for dt in [1.0 / 60.0, 1.0 / 80.0] {
        let mut rig = Rig::begun(song(1, "a", &cover(), true), 0.0, false);
        rig.dt = dt;
        let mut acts = 0;
        for _ in 0..(60.0 / dt) as usize {
            rig.on();
            acts += rig.acts.len();
        }
        rig.whole(true);
        assert!((1500..=1810).contains(&acts), "{acts} acts in 60 s");

        let mut jump = Rig::begun(song(1, "a", &cover(), true), 0.0, false);
        jump.dt = dt;
        jump.at = 60.0;
        jump.play(8.0);
        jump.whole(true);
        assert_eq!(jump.view.next, None);
        assert!(!jump.live().baked);
    }
}

#[test]
fn two_sheets_and_spares_for_a_change() {
    let c = cover();
    // Most sheets in a change and right after it, for each kind.
    let most = |rig: &mut Rig| {
        let (mut most, mut before) = (0, None);
        for _ in 0..600 {
            rig.on();
            most = most.max(rig.sheets.len());
            if before.is_some() && rig.view.next.is_none() && rig.course.next.is_none() {
                assert_eq!(rig.sheets.len(), rig.course.kept());
                return most;
            }
            before = rig.view.next;
        }
        panic!("the change does not end");
    };
    let mut rig = Rig::begun(song(1, "a", &c, true), 50.0, false);
    rig.play(1.0);
    assert_eq!(rig.sheets.len(), 1, "its ground can be laid again");
    rig.change(song(2, "a", &c, true), 0.0);
    assert_eq!(most(&mut rig), 3);
    assert_eq!(rig.sheets.len(), 2, "nothing paints the ghost of song 1 again");
    rig.change(song(3, "b", &cover(), true), 0.0);
    assert_eq!(most(&mut rig), 3);
    rig.at = 100.0;
    rig.play(8.0);
    assert_eq!(rig.sheets.len(), 1);
    rig.at = 20.0;
    assert_eq!(most(&mut rig), 3);
    rig.course.reshape();
    assert_eq!(most(&mut rig), 3);

    let bake = |rig: &Rig| {
        rig.acts.iter().find_map(|act| match act {
            Act::Bake {
                from,
                to,
                go,
                blade,
                clocks,
            } => Some((*from, *to, *go, *blade, *clocks)),
            _ => None,
        })
    };

    // A change inside a change: baked at once into the sheet that the next one lays anew.
    rig.change(song(4, "b", &c, true), 0.0);
    rig.play(2.0);
    assert!(rig.view.next.is_some());
    rig.change(song(5, "c", &c, true), 0.0);
    let view = rig.view;
    rig.on();
    assert_eq!(rig.sheets.len(), 3);
    // What is on screen is baked as it stands.
    let (next, go, blade) = view.next.unwrap();
    let (from, to, gone, knife, clocks) = bake(&rig).unwrap();
    assert_eq!(
        (from, gone, knife, clocks),
        ([view.live, next], go, blade, view.clocks)
    );
    assert_eq!((rig.view.live, rig.view.next), (to, None));
    assert_eq!(rig.view.clocks[0], view.clocks[1]);
    most(&mut rig);
    rig.whole(true);

    // Back in the song during a change: the ground is still needed, so a sheet more is made.
    rig.change(song(6, "c", &c, true), 0.0);
    rig.play(2.0);
    assert!(rig.view.next.is_some());
    rig.at = 0.0;
    let view = rig.view;
    rig.on();
    assert_eq!(rig.sheets.len(), 4);
    // What is on screen stands until it is baked.
    assert_eq!(
        (rig.view.live, rig.view.next, rig.view.clocks),
        (view.live, view.next, view.clocks)
    );
    rig.on();
    let (next, ..) = view.next.unwrap();
    assert_eq!(bake(&rig).map(|b| b.0), Some([view.live, next]));
    most(&mut rig);
    rig.whole(false);
}

#[test]
fn the_old_wall_stays_until_the_new_one_is_painted() {
    for (record, seconds) in [("b", 2.6), ("a", 3.6)] {
        let c = cover();
        let mut rig = Rig::begun(song(1, "a", &c, true), 40.0, false);
        rig.play(1.0);
        let old = rig.at as f32;
        let wall = rig.live().clone();
        rig.change(song(2, record, &c, true), 0.0);
        let mut goes = Vec::new();
        for _ in 0..600 {
            rig.on();
            let at = rig.at as f32;
            let Some((next, go, blade)) = rig.view.next else {
                assert_eq!(*rig.live() == wall, goes.is_empty());
                if !goes.is_empty() {
                    assert_eq!(rig.view.clocks, [at, at]);
                    break;
                }
                assert_eq!(rig.view.clocks, [old, at]);
                continue;
            };
            assert_eq!(rig.view.clocks, [old, at]);
            assert!(blade);
            if goes.is_empty() {
                // It was up to date before it began to take over.
                let grounds = rig.sheets[&next]
                    .layers
                    .iter()
                    .filter(|l| l.1 == Set::Ground)
                    .count();
                assert_eq!(grounds, if record == "b" { 80 } else { 0 });
                assert!(rig.course.next.as_ref().unwrap().paint.laid >= at - 0.05);
            }
            goes.push(go);
        }
        assert!(
            (goes.len() as f32 / 60.0 - seconds).abs() < 0.05,
            "{} pictures",
            goes.len()
        );
        assert!(
            goes.windows(2)
                .all(|w| ((w[1] - w[0]) * seconds * 60.0 - 1.0).abs() < 0.02)
        );
        assert_eq!(goes.last(), Some(&1.0));
        rig.whole(record == "b");
        assert_eq!(rig.live().ghosts, usize::from(record == "a"));
    }
}

#[test]
fn quick_steps_end_on_the_last() {
    let c = cover();
    let mut rig = Rig::begun(song(1, "a", &c, true), 30.0, false);
    for key in 2..12 {
        rig.change(song(key, "a", &c, true), 0.0);
        rig.play(0.2);
    }
    for at in [100.0, 20.0, 150.0] {
        rig.at = at;
        rig.play(0.1);
    }
    rig.settle();
    rig.whole(false);
    assert!(!rig.live().baked);

    // The same once the knife is on screen.
    rig.change(song(20, "b", &c, true), 0.0);
    rig.play(1.5);
    assert!(rig.view.next.is_some());
    for at in [100.0, 20.0, 150.0] {
        rig.at = at;
        rig.play(0.1);
    }
    rig.settle();
    rig.whole(true);
}

#[test]
fn a_seek_while_it_waits_keeps_the_knife() {
    let c = cover();
    let mut rig = Rig::begun(song(1, "a", &c, true), 30.0, false);
    rig.change(song(2, "a", &c, true), 90.0);
    while rig
        .course
        .next
        .as_ref()
        .is_none_or(|next| next.stage != Stage::Cross(0.0))
    {
        rig.on();
    }
    rig.at = 10.0;
    while rig.view.next.is_none() {
        rig.on();
    }
    assert!(rig.view.next.unwrap().2, "it melts");
    rig.settle();
    rig.whole(false);
}

#[test]
fn fewer_pixels_let_a_change_come_sooner() {
    let c = cover();
    let mut rig = Rig::begun(song(1, "a", &c, true), 30.0, true);
    let wait = |rig: &mut Rig, key: u64| {
        let record = ["a", "b"][key as usize % 2];
        rig.change(song(key, record, &c, true), 0.0);
        let mut pictures = 0;
        while rig.view.next.is_none() {
            rig.on();
            pictures += 1;
        }
        rig.settle();
        pictures
    };
    let full = wait(&mut rig, 3);
    rig.course.pixels(0.36);
    rig.course.shrink();
    // Not before the small sheets are there.
    rig.on();
    assert_eq!(rig.course.limit, 0.3);
    rig.play(0.1);
    assert!((rig.course.limit - 0.3 / 0.36).abs() < 1e-6);
    let small = wait(&mut rig, 4);
    assert!(small * 2 < full, "{small} pictures in place of {full}");
}

#[test]
fn a_long_song_is_soon_painted_again() {
    for (shared, most) in [(true, 300), (false, 90)] {
        let mut rig = Rig::begun(song(LONG, "a", &cover(), true), 7000.0, shared);
        rig.play(1.0);
        rig.whole(true);
        rig.at -= 500.0;
        let mut pictures = 0;
        while rig.view.next.is_none() {
            rig.on();
            pictures += 1;
            assert!(pictures < most, "still not painted after {pictures}");
        }
        println!("{pictures} pictures, shared {shared}");
        rig.settle();
        // `whole` would find a stroke that is down twice.
        rig.play(10.0);
        rig.whole(true);
    }
}

#[test]
fn a_late_cover_of_another_shape_keeps_the_knife() {
    let c = cover();
    let mut rig = Rig::begun(song(1, "a", &c, true), 30.0, false);
    rig.change(song(2, "b", &c, true), 0.0);
    rig.on();
    assert!(rig.course.next.is_some() && rig.view.next.is_none());
    let mut wide = song(2, "b", &cover(), true);
    (wide.wall.sw, wide.wall.sh) = (1.25, 0.8);
    rig.song = Arc::new(wide);
    while rig.view.next.is_none() {
        rig.on();
    }
    assert!(rig.view.next.unwrap().2, "it melts");
    rig.settle();
    rig.whole(true);
}

/// Everything that can happen to a wall, in any order and also while a change is under way.
/// `picture` checks each picture, `whole` what is there at rest.
#[test]
fn any_sequence_ends_well() {
    for seed in 1..=300u64 {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut dice = |sides: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 20) % sides
        };
        let covers = [cover(), cover(), cover()];
        let make = |key: u64, cover: usize, wide: bool, measured: bool| {
            let record = ["a", "b"][key as usize % 2];
            let mut song = song(key, record, &covers[cover], measured);
            if wide {
                song.wall.w = 3.4;
            }
            song
        };
        let (mut key, mut cover, mut wide, mut measured) = (1, 0, false, true);
        let first = make(key, cover, wide, measured);
        let mut rig = Rig::begun(first, dice(200) as f64, seed % 2 == 0);
        rig.dt = 1.0 / 30.0;
        for _ in 0..4 + dice(8) {
            match dice(9) {
                0 | 1 => {
                    (key, cover) = (1 + dice(5), dice(3) as usize);
                    measured = dice(3) > 0;
                    rig.change(make(key, cover, wide, measured), dice(30) as f64);
                }
                2 | 3 => rig.at = dice(230) as f64,
                4 => rig.playing = !rig.playing,
                5 => {
                    wide = !wide;
                    rig.song = Arc::new(make(key, cover, wide, measured));
                    rig.course.reshape();
                }
                6 => {
                    rig.course.pixels(1.0 / (1 + dice(3)) as f32);
                    rig.course.shrink();
                }
                7 => {
                    if dice(2) == 0 {
                        measured = true;
                    } else {
                        cover = dice(3) as usize;
                    }
                    rig.song = Arc::new(make(key, cover, wide, measured));
                }
                _ => rig.still = !rig.still,
            }
            for _ in 0..dice(50) {
                rig.on();
            }
        }
        rig.playing = false;
        // The picture that the pause itself brings.
        rig.on();
        let mut pictures = 0;
        while rig.course.moves() {
            rig.on();
            pictures += 1;
            assert!(pictures < 1000, "sequence {seed} does not come to rest");
        }
        assert!(rig.view.next.is_none() && rig.sheets.len() == rig.course.kept(), "{seed}");
        assert!(!rig.live().baked, "{seed}");
        rig.whole(rig.live().ghosts == 0);
    }
}

#[test]
fn late_rows_run_in() {
    let c = cover();
    let mut rig = Rig::begun(song(1, "a", &c, false), 0.0, false);
    rig.play(20.0);
    assert!(rig.live().layers.iter().all(|l| l.1 == Set::Ground));
    // Without strokes there is nothing to take back either.
    rig.at = 12.0;
    rig.play(1.0);
    assert!(rig.view.next.is_none() && rig.sheets.len() == rig.course.kept());
    rig.at = 20.0;
    rig.change(song(1, "a", &c, true), rig.at);
    // The paint of twenty seconds does not appear at once.
    rig.on();
    assert!(rig.live().layers.iter().all(|l| l.1 == Set::Ground));
    rig.settle();
    rig.whole(true);
    // The same song prepared again changes nothing.
    rig.song = Arc::new(song(1, "a", &c, true));
    rig.play(0.5);
    assert!(rig.view.next.is_none() && rig.sheets.len() == rig.course.kept());
}

#[test]
fn missing_paint_comes_in_over_seconds() {
    for jump in [false, true] {
        let c = cover();
        let mut rig = Rig::begun(song(1, "a", &c, jump), 5.0, false);
        if jump {
            rig.at = 100.0;
        } else {
            rig.change(song(1, "a", &c, true), 30.0);
        }
        let mut melt = 0;
        for _ in 0..600 {
            rig.on();
            melt += usize::from(rig.view.next.is_some());
        }
        // Five seconds at 60 a second.
        assert!((290..=335).contains(&melt), "{melt} pictures of melting");
        rig.whole(true);
    }
}

#[test]
fn a_late_cover_melts_in() {
    let mut rig = Rig::begun(song(1, "a", &cover(), true), 5.0, false);
    rig.change(song(1, "a", &cover(), true), 5.0);
    while rig.view.next.is_none() {
        rig.on();
    }
    assert!(!rig.view.next.unwrap().2);
    rig.settle();
    rig.whole(true);
    assert_eq!(rig.live().ghosts, 0);
}

#[test]
fn another_wall_is_painted_out_of_sight() {
    let c = cover();
    let mut rig = Rig::begun(song(1, "a", &c, true), 60.0, false);
    rig.play(0.5);
    let (old, wall) = (rig.view.live, rig.live().clone());
    let mut wide = song(1, "a", &c, true);
    wide.wall.w = 3.4;
    rig.song = Arc::new(wide);
    rig.course.reshape();
    let mut melt = 0;
    for _ in 0..600 {
        rig.on();
        if rig.view.live != old {
            break;
        }
        assert_eq!(*rig.live(), wall);
        if let Some((next, _, blade)) = rig.view.next {
            assert!(!blade);
            assert!(!rig.sheets[&next].layers.is_empty());
            melt += 1;
        } else {
            assert_eq!(melt, 0);
        }
    }
    assert!((52..=56).contains(&melt), "{melt} pictures of melting");
    rig.on();
    rig.whole(true);

    let count = |acts: &[Act]| {
        [
            acts.iter().filter(|a| matches!(a, Act::Make(_))).count(),
            acts.iter()
                .filter(|a| matches!(a, Act::Carry { scrape: None, .. }))
                .count(),
            acts.iter().filter(|a| matches!(a, Act::Free(_))).count(),
        ]
    };
    rig.course.shrink();
    let mut sum = [0; 3];
    for _ in 0..12 {
        rig.on();
        for (sum, n) in sum.iter_mut().zip(count(&rig.acts)) {
            *sum += n;
        }
        assert!(rig.view.next.is_none());
    }
    assert_eq!(sum, [1, 1, 1]);
    // `whole` would find a stroke that is down twice.
    rig.whole(true);
}

#[test]
fn it_comes_to_rest() {
    let c = cover();
    let mut rig = Rig::begun(song(1, "a", &c, true), 10.0, false);
    rig.play(0.51);
    rig.playing = false;
    rig.on();
    rig.on();
    assert!(!rig.course.moves());
    rig.whole(true);
    rig.on();
    assert!(rig.acts.is_empty());

    rig.playing = true;
    rig.change(song(2, "a", &c, true), 0.0);
    rig.play(1.5);
    assert!(rig.view.next.is_some());
    rig.playing = false;
    rig.settle();
    rig.on();
    assert!(!rig.course.moves());

    let mut rig = Rig::begun(song(1, "a", &c, true), 0.0, false);
    rig.still = true;
    let (mut melts, mut melting) = (0, false);
    for _ in 0..16 * 60 {
        rig.on();
        if let Some((_, _, blade)) = rig.view.next {
            assert!(!blade);
            melts += usize::from(!melting);
        }
        melting = rig.view.next.is_some();
        // Nothing is ever laid on the wall that is seen.
        assert!(
            rig.acts
                .iter()
                .all(|a| !matches!(a, Act::Lay { sheet, .. } if *sheet == rig.view.live))
        );
    }
    assert_eq!(melts, 2);
    rig.playing = false;
    rig.settle();
    rig.on();
    assert!(!rig.course.moves());
    rig.whole(true);
}

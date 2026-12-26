//! All that moves on the lake, without the card: what is news in the feed, one step of time, and
//! the numbers that `water.wgsl` reads.

use std::f32::consts::PI;
use std::sync::Arc;

use phlow_audio::{Row, SongRows};

use super::calm;
use super::change::{Change, dusk};
use super::day::Day;
use super::music::{Forecast, Sound, coast, sound};
use super::water::{SIGNAL_RATE, Water};
use crate::colour::{ease, hash, mix};
use crate::{Layout, Rect, Song, Tick};

/// How deep the sleeve stands in the water, in heights of the window.
pub(super) const DIP: f32 = 0.036;
/// The eye over the water: a point `y` under the horizon is `EYE / y` away.
const EYE: f32 = 0.36;
/// Covers have this many pixels on the longer side, as in the approved version, or fewer.
const COVER: f32 = 512.0;
/// So far inside the sleeve nothing is drawn, in heights of the window.
const INSIDE: f32 = 0.01;
/// More than any sleeve is wide: all is drawn.
const NOWHERE: f32 = 1e3;

/// Numbers in a block: `Now` in `water.wgsl`.
pub(super) const NUMBERS: usize = 56;

/// The inputs to the final pass above the horizon, where waves and drops have no effect.
#[derive(PartialEq)]
pub(super) struct Above {
    frame: [f32; 4],
    sleeve: [f32; 2],
    horizon: f32,
    night: f32,
    shade: [f32; 4],
    words: [f32; 4],
    bar: [f32; 4],
    inside: f32,
}

/// Where things stand, in heights of the window.
pub(super) struct Stage {
    aspect: f32,
    /// What the sky shows.
    pub span: [f32; 2],
    /// The horizon, from below.
    pub horizon: f32,
    /// The longer side of the sleeve.
    side: f32,
}

impl Stage {
    pub fn new(layout: &Layout) -> Self {
        let [w, h] = layout.size.map(|side| side.max(1.0));
        let sleeve = layout.sleeve;
        Self {
            aspect: w / h,
            span: [w / h * 1.5, 0.86],
            horizon: 1.0 - (sleeve.y + sleeve.h) / h + DIP,
            side: sleeve.w.max(sleeve.h).max(1.0) / h,
        }
    }

    /// The sides of the sleeve with a cover of this ratio.
    pub fn sides(&self, ratio: f32) -> [f32; 2] {
        [self.side * ratio.min(1.0), self.side / ratio.max(1.0)]
    }
}

/// What the shader has to know of a cover.
#[derive(Clone, Copy)]
pub(super) struct Face {
    pub ratio: f32,
    /// Pixels on its longer side.
    pub longest: f32,
}

impl Face {
    /// Its levels count from another one than those of the approved covers.
    pub fn fine(&self) -> f32 {
        (self.longest / COVER).log2()
    }
}

/// The finest level of a cover that does not sparkle where its longer side has so many pixels.
fn bound(longest: f32, pixels: f32) -> f32 {
    (longest / pixels).log2().max(0.0)
}

/// What the card has to hear of.
#[derive(Default)]
pub(super) struct News {
    /// The slot that the cover of the song goes into.
    pub cover: Option<usize>,
    pub shore: bool,
}

pub(super) struct Lake {
    song: Arc<Song>,
    forecast: Option<Forecast>,
    pub water: Water,
    pub change: Change,
    shades: Shades,
}

fn read(rows: Option<&SongRows>) -> (Option<Forecast>, Vec<f32>) {
    let Some(rows) = rows else {
        return (None, coast(&[]));
    };
    let forecast = Forecast::new(rows.row(Row::Loudness), rows.row(Row::Onset));
    (Some(forecast), coast(rows.shape()))
}

impl Lake {
    /// At the first picture: everything stands where it belongs in this second.
    pub fn open(tick: &Tick, light: f32) -> Self {
        let inputs = &tick.inputs;
        let song = &inputs.song;
        let (forecast, coast) = read(song.rows.as_deref());
        let day = Day::read(&song.cover.grid);
        let mut lake = Self {
            song: song.clone(),
            forecast,
            water: Water::new(f64::from(hash(&song.record) % 400)),
            change: Change::new(day, coast, dusk(song.place), light),
            shades: Shades::new(&inputs.layout),
        };
        // The step of this picture comes after it.
        let before = tick.at - f64::from(tick.dt);
        if let Some(storm) = lake.forecast.as_ref().map(|f| f.at(before)) {
            lake.water.storm = storm;
            if inputs.clock.playing && !inputs.layout.still {
                lake.water.calm = 0.0;
                lake.prefill(before);
            }
        }
        lake
    }

    /// Takes over another song, or the same one with news.
    pub fn follow(&mut self, tick: &Tick) -> News {
        let song = &tick.inputs.song;
        if Arc::ptr_eq(song, &self.song) {
            return News::default();
        }
        let old = std::mem::replace(&mut self.song, song.clone());
        // The same record can bring a better copy of its cover, or a stand-in for each song.
        let cover = (!Arc::ptr_eq(&old.cover, &song.cover)).then(|| {
            let day = Day::read(&song.cover.grid);
            self.change.record(day, old.record != song.record)
        });
        let rows = |song: &Song| song.rows.as_ref().map(Arc::as_ptr);
        let other = old.key != song.key;
        let shore = other || rows(&old) != rows(song);
        if shore {
            let (forecast, coast) = read(song.rows.as_deref());
            self.forecast = forecast;
            if other {
                self.change.song(coast, dusk(song.place));
            } else {
                self.change.shore(coast);
                // The storm stays, since clouds and mist would jump: it follows once the song
                // plays.
                if self.water.calm >= 1.0 {
                    self.prefill(tick.at - f64::from(tick.dt));
                }
            }
        }
        News { cover, shore }
    }

    fn prefill(&mut self, at: f64) {
        let Some((rows, forecast)) = self.song.rows.as_deref().zip(self.forecast.as_ref()) else {
            return;
        };
        let at = (at - f64::from(self.water.signal_frac()) / SIGNAL_RATE as f64).max(0.0);
        self.water.prefill(&|s| sound(rows, forecast, s), at);
    }

    /// A press on the water, in logical pixels.
    pub fn touch(&mut self, at: [f32; 2], layout: &Layout) {
        let [w, h] = layout.size.map(|side| side.max(1.0));
        let y = at[1] / h - (1.0 - Stage::new(layout).horizon);
        if y < 0.02 || layout.still {
            return;
        }
        let z = EYE / y;
        self.water.touch((at[0] - w / 2.0) / h * z, z);
    }

    /// The water hears the song now.
    fn hears(&self, tick: &Tick) -> bool {
        tick.inputs.clock.playing && !tick.inputs.layout.still && self.forecast.is_some()
    }

    /// The water goes over into a mirror.
    pub fn settles(&self, tick: &Tick) -> bool {
        self.water.calm < 1.0 && !self.hears(tick)
    }

    /// Nothing in the foreground moves: only the sky may still.
    pub fn stands(&self, layout: &Layout) -> bool {
        self.water.rests() && self.shades.arrived(layout)
    }

    pub fn advance(&mut self, tick: &Tick, light: f32) {
        let layout = &tick.inputs.layout;
        let playing = tick.inputs.clock.playing;
        let hears = self.hears(tick);
        let Self {
            song,
            forecast,
            water,
            change,
            shades,
        } = self;
        let hear = song.rows.as_deref().zip(forecast.as_ref());
        let hear = hear.map(|(rows, forecast)| move |s: f64| sound(rows, forecast, s));
        if layout.still {
            // One picture shows the state of this second.
            let now = hear.map(|hear| hear(tick.at));
            water.calm = 1.0;
            water.drops.clear();
            water.breath = now.filter(|_| playing).map_or(0.3, |now| now.loud);
            if let Some(now) = now {
                water.storm = now.weather;
            }
            change.finish(light);
            *shades = Shades::new(layout);
            return;
        }
        let [w, h] = layout.size.map(|side| side.max(1.0));
        let hear = hear.as_ref().filter(|_| hears);
        let hear = hear.map(|hear| hear as &dyn Fn(f64) -> Sound);
        water.advance(tick.dt, tick.at, w / h, hear);
        water.drift += f64::from(change.advance(tick.dt, light));
        shades.advance(tick.dt, layout);
    }

    /// `size` is that of the picture. The faces are those of the two slots.
    pub fn numbers(
        &self,
        stage: &Stage,
        layout: &Layout,
        size: [u32; 2],
        faces: [Face; 2],
    ) -> ([f32; NUMBERS], Option<Above>) {
        let Self {
            water,
            change,
            shades,
            ..
        } = self;
        let [width, height] = size.map(|side| side as f32);
        // Picture pixels in a logical one.
        let (across, unit) = (
            width / layout.size[0].max(1.0),
            height / layout.size[1].max(1.0),
        );
        let (day, evening) = (change.day(), change.dusk());
        let (alive, storm) = (water.alive(), water.storm);
        let (place, bright) = change.light();
        let late = ease(place * 1.25 - 0.25);
        let horizon: [f32; 3] = std::array::from_fn(|i| {
            mix(day.horizon[i], day.late[i], late) * mix(1.0, 0.66, evening)
        });
        let up = 0.038 + 0.25 * (PI * place.clamp(0.02, 0.98)).sin();

        let front = change.front();
        let [front, behind] = [faces[front], faces[1 - front]];
        let sides = [front, behind].map(|face| stage.sides(face.ratio));
        let bounds = [front, behind].map(|face| bound(face.longest, stage.side * height));
        // While one cover goes over into the next, or without motion, what is under the sleeve can
        // show through it.
        let inside = if change.back() > 0.0 || layout.still || layout.there < 1.0 {
            NOWHERE
        } else {
            INSIDE
        };

        let with = |[r, g, b]: [f32; 3], a: f32| [r, g, b, a];
        let sleeve = layout.sleeve;
        let top = (layout.bar - 120.0)
            .max(sleeve.y + sleeve.h)
            .min(layout.bar + 22.0);
        let words = shades.at;
        let words = [
            words.x * across,
            words.y * unit,
            words.w * across,
            words.h * unit,
        ];
        let frame = [width, height, stage.span[0], stage.span[1]];
        let night = day.night.max(evening * 0.9);
        let shade = with(day.shade, ease(shades.bar));
        let bar = [ease(shades.words), top * unit, layout.bar * unit, unit];
        let fog = change.veil();
        let rows = [
            frame,
            [sides[0][0], sides[0][1], sides[1][0], sides[1][1]],
            with(
                day.zenith.map(|v| v * mix(1.0, 0.5, evening)),
                water.drift as f32,
            ),
            with(horizon, water.blow as f32),
            with(day.sun, bright),
            with(day.deep, stage.horizon),
            [
                (place - 0.5) * 0.9,
                up,
                storm,
                mix(0.62, 1.15, water.breath),
            ],
            [night, stage.aspect, change.shores().2, change.back()],
            [
                ease(1.0 - storm / 0.5),
                mix(0.10, mix(calm::CHOP[0], calm::CHOP[1], storm), alive),
                alive,
                mix(0.10, mix(calm::SWELL[0], calm::SWELL[1], storm), alive),
            ],
            [water.signal_frac(), fog, front.fine(), behind.fine()],
            shade,
            words,
            bar,
            [bounds[0], bounds[1], inside, 0.0],
        ];
        let mut numbers = [0.0; NUMBERS];
        for (to, row) in numbers.as_chunks_mut::<4>().0.iter_mut().zip(rows) {
            *to = row;
        }
        // The fog changes with the passage even between redraws of the sky.
        let above = (fog == 0.0).then_some(Above {
            frame,
            sleeve: sides[0],
            horizon: stage.horizon,
            night,
            shade,
            words,
            bar,
            inside,
        });
        (numbers, above)
    }
}

/// The numbers for the glow of one cover.
pub(super) fn glow(sides: [f32; 2], span: [f32; 2], face: Face) -> [f32; NUMBERS] {
    let mut numbers = [0.0; NUMBERS];
    numbers[2..4].copy_from_slice(&span);
    numbers[4..6].copy_from_slice(&sides);
    numbers[38] = face.fine();
    numbers
}

/// How far the water is darkened under the bar and under the words, 0 to 1.
struct Shades {
    bar: f32,
    words: f32,
    /// Where the shade of the words is. It glides from one place to the next.
    at: Rect,
    from: Rect,
    goal: Rect,
    /// 0 to 1, how far it has come.
    way: f32,
    /// Of the window.
    size: [f32; 2],
}

/// Seconds in which the shades come, and in which that of the bar goes.
const COME: f32 = 0.25;
const GO: f32 = 0.9;

impl Shades {
    fn new(layout: &Layout) -> Self {
        let [bar, words] = Self::goals(layout);
        Self {
            bar,
            words,
            at: layout.words,
            from: layout.words,
            goal: layout.words,
            way: 1.0,
            size: layout.size,
        }
    }

    /// The flat look gives the bar a ground of its own.
    fn goals(layout: &Layout) -> [f32; 2] {
        let words = layout.words.w > 0.0 && layout.words.h > 0.0;
        [layout.awake && !layout.flat, words].map(|on| if on { 1.0 } else { 0.0 })
    }

    fn advance(&mut self, dt: f32, layout: &Layout) {
        let go = |v: f32, goal: f32, down: f32| {
            if goal > v {
                (v + dt / COME).min(goal)
            } else {
                (v - dt / down).max(goal)
            }
        };
        let [bar, words] = Self::goals(layout);
        // Nobody sees it move where it does not show, and in another window all has moved.
        let jumps = self.words == 0.0 || self.size != layout.size;
        self.size = layout.size;
        self.bar = go(self.bar, bar, GO);
        self.words = go(self.words, words, COME);
        if words == 0.0 {
            return;
        }
        if self.goal != layout.words {
            (self.from, self.goal, self.way) = (self.at, layout.words, 0.0);
        }
        self.way = if jumps {
            1.0
        } else {
            (self.way + dt / COME).min(1.0)
        };
        self.at = if self.way < 1.0 {
            let t = ease(self.way);
            let to = |from: f32, goal: f32| mix(from, goal, t);
            Rect {
                x: to(self.from.x, self.goal.x),
                y: to(self.from.y, self.goal.y),
                w: to(self.from.w, self.goal.w),
                h: to(self.from.h, self.goal.h),
            }
        } else {
            self.goal
        };
    }

    fn arrived(&self, layout: &Layout) -> bool {
        let goals = Self::goals(layout);
        // While the words go, their shade stays where it is.
        [self.bar, self.words] == goals && (goals[1] == 0.0 || self.at == layout.words)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use phlow_audio::{RowsBuilder, StreamSpec};

    use super::*;
    use crate::{Clock, Cover, Inputs};

    #[test]
    fn a_small_reflection_is_read_coarser() {
        for (longest, pixels, want) in [
            (512.0, 232.0, 1.142),
            (512.0, 336.0, 0.608),
            (512.0, 560.0, 0.0),
            (64.0, 232.0, 0.0),
        ] {
            let got = bound(longest, pixels);
            assert!((got - want).abs() < 0.001, "{longest} at {pixels}: {got}");
        }
    }

    #[test]
    fn shades_come_and_go() {
        let mut layout = Layout {
            size: [960.0, 600.0],
            scale: 1.0,
            sleeve: Rect::default(),
            words: Rect::default(),
            bar: 490.0,
            awake: true,
            still: false,
            flat: false,
            covered: false,
            there: 1.0,
        };
        let mut shades = Shades::new(&layout);
        assert!(shades.arrived(&layout));
        assert_eq!([shades.bar, shades.words], [1.0, 0.0]);
        layout.awake = false;
        layout.words = Rect {
            x: 30.0,
            y: 480.0,
            w: 200.0,
            h: 60.0,
        };
        shades.advance(0.45, &layout);
        assert!((shades.bar - 0.5).abs() < 1e-5 && !shades.arrived(&layout));
        assert_eq!((shades.words, shades.at), (1.0, layout.words));
        shades.advance(0.46, &layout);
        assert!(shades.arrived(&layout));

        // The words keep their place while they go, and the flat bar needs no shade.
        let was = layout.words;
        (layout.words, layout.awake, layout.flat) = (Rect::default(), true, true);
        shades.advance(0.1, &layout);
        assert!(shades.words > 0.0 && shades.at == was);
        assert_eq!(shades.bar, 0.0);

        // Other words before it is gone: it glides to them, and then the lake may rest.
        layout.awake = false;
        layout.words = Rect { w: 600.0, ..was };
        shades.advance(0.125, &layout);
        assert!((shades.at.w - 400.0).abs() < 0.01, "{:?}", shades.at);
        assert!(!shades.arrived(&layout));
        shades.advance(0.13, &layout);
        assert_eq!(shades.at, layout.words);
        assert!(shades.arrived(&layout));

        // In a window of another size it is there at once.
        (layout.size, layout.words) = ([800.0, 600.0], was);
        shades.advance(0.01, &layout);
        assert_eq!(shades.at, was);
    }

    /// A paused moment of a loud song.
    fn tick(song: Song) -> Tick {
        let now = Instant::now();
        let layout = Layout {
            size: [960.0, 600.0],
            scale: 1.0,
            sleeve: Rect::default(),
            words: Rect::default(),
            bar: 490.0,
            awake: false,
            still: false,
            flat: false,
            covered: false,
            there: 1.0,
        };
        let inputs = Inputs {
            song: Arc::new(song),
            next: None,
            clock: Clock {
                position: 8.0,
                at: now,
                playing: false,
            },
            layout,
            hand: None,
            press: None,
            every: Duration::ZERO,
            quality: 1.0,
        };
        Tick {
            inputs: Arc::new(inputs),
            stirs: 1,
            changed: true,
            now,
            dt: 1.0 / 60.0,
            at: 8.0,
        }
    }

    #[test]
    fn news_of_the_same_song() {
        let song = |cover: &Arc<Cover>, rows| Song {
            key: 1,
            record: "a".into(),
            seed: "b".into(),
            cover: cover.clone(),
            rows,
            length: 10.0,
            place: (0, 1),
        };
        let cover = Arc::new(Cover::plain([90, 40, 30]));
        let mut lake = Lake::open(&tick(song(&cover, None)), 0.8);

        // Rows come to the calm lake: the rings are on their way before it wakes.
        let rate = 24_000;
        let mut builder = RowsBuilder::new(StreamSpec { rate, channels: 1 });
        let tone = |i: u32| (i as f32 / rate as f32 * 100.0 * PI).sin() * 0.6;
        builder.feed(&(0..rate * 10).map(tone).collect::<Vec<_>>());
        let rows = builder.finish().map(Arc::new);
        assert!(rows.is_some());
        assert!(lake.water.signal.iter().all(|v| *v == 0.0));
        let news = lake.follow(&tick(song(&cover, rows.clone())));
        assert!(news.shore && news.cover.is_none());
        assert!(lake.water.signal.iter().any(|v| v.abs() > 0.01));

        // A better copy of the cover goes over without fog, another record's with it.
        for (record, fog) in [("a", false), ("c", true)] {
            let copy = Arc::new(Cover::plain([90, 40, 30]));
            let mut song = song(&copy, rows.clone());
            song.record = record.into();
            let tick = tick(song);
            assert!(lake.follow(&tick).cover.is_some());
            (0..51).for_each(|_| lake.advance(&tick, 0.8));
            assert_eq!(lake.change.veil() > 0.1, fog);
            (0..60).for_each(|_| lake.advance(&tick, 0.8));
        }
    }
}

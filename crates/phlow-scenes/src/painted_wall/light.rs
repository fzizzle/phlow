//! The light in the room, which follows the music, the hand and the window.

use std::time::Duration;

use phlow_audio::{Row, SongRows};

use super::calm;
use crate::colour::{ease, mix};
use crate::{Inputs, Rect, Tick};

const BANDS: [Row; 6] = [
    Row::Sub,
    Row::Bass,
    Row::LowMid,
    Row::Mid,
    Row::Presence,
    Row::Air,
];
/// The lamp stays with the hand for so long after its last move.
const HAND: Duration = Duration::from_millis(3200);
/// Seconds in which the light goes over to another song or sleeve.
const EASE: f32 = 0.3;
/// Seconds in which sleeves of two shapes may both be seen, so that the wall is needed behind them.
const CROSSING: f32 = 0.45;
/// Nearer than this a follower has arrived. The lamp has at `CLOSE` logical pixels.
const NEAR: f32 = 0.004;
const CLOSE: f32 = 0.6;

/// Lengths are logical pixels.
pub(crate) struct Room {
    pub lamp: [f32; 2],
    pub bands: [f32; 6],
    pub glow: f32,
    pub foot: f32,
    pub swell: f32,
    pub calm: f32,
    pub floor: [f32; 3],
    pub sleeve: Rect,
    /// Where the words are or were last, and how much of their shade is there.
    pub words: Rect,
    pub quiet: f32,
    /// Nothing is seen behind the sleeve.
    pub skip: bool,
    /// How much of the sleeve is there, for its shadow.
    pub there: f32,
    /// Of the last picture: song, sleeve and window. `None` before the first.
    last: Option<(u64, Rect, [f32; 2])>,
    /// Since another song or sleeve came.
    since: f32,
    /// Calm and floor, the sleeve, the words, and how much of their shade.
    tone: Glide<4>,
    hang: Glide<4>,
    shade: Glide<4>,
    dim: Glide<1>,
}

/// Goes to another goal in `EASE` seconds, whatever the distance.
#[derive(Clone, Copy)]
struct Glide<const N: usize> {
    from: [f32; N],
    to: [f32; N],
    now: [f32; N],
    since: f32,
}

impl<const N: usize> Glide<N> {
    fn at(goal: [f32; N]) -> Self {
        Self {
            from: goal,
            to: goal,
            now: goal,
            since: EASE,
        }
    }

    /// True while it is under way.
    fn go(&mut self, goal: [f32; N], dt: f32) -> bool {
        if goal != self.to {
            (self.from, self.to, self.since) = (self.now, goal, 0.0);
        }
        self.since += dt;
        // A little less, since eighteen steps of a sixtieth do not add up to it exactly.
        if self.since >= EASE - 1e-3 {
            self.now = self.to;
        } else {
            let t = ease(self.since / EASE);
            self.now = std::array::from_fn(|i| mix(self.from[i], self.to[i], t));
        }
        self.now != self.to
    }
}

fn numbers(r: Rect) -> [f32; 4] {
    [r.x, r.y, r.w, r.h]
}

fn rect([x, y, w, h]: [f32; 4]) -> Rect {
    Rect { x, y, w, h }
}

impl Room {
    pub fn new() -> Self {
        let nowhere = Rect::default();
        Self {
            lamp: [0.0; 2],
            bands: [0.0; 6],
            glow: 0.0,
            foot: 0.0,
            swell: 0.0,
            calm: 0.0,
            floor: [0.0; 3],
            sleeve: nowhere,
            words: nowhere,
            quiet: 0.0,
            skip: true,
            there: 1.0,
            last: None,
            since: CROSSING,
            tone: Glide::at([0.0; 4]),
            hang: Glide::at([0.0; 4]),
            shade: Glide::at([0.0; 4]),
            dim: Glide::at([0.0]),
        }
    }

    /// The light as the last seconds of the song have left it.
    fn recall(&mut self, rows: &SongRows, at: f64) {
        const STEP: f32 = 0.1;
        let near = |v: &mut f32, goal: f32, up: f32, down: f32| {
            let slow = if goal > *v { up } else { down };
            *v = goal + (*v - goal) * (-STEP / slow).exp();
        };
        self.bands = [calm::BAND_REST; 6];
        for i in (0..150).rev() {
            let second = (at - f64::from(i) * f64::from(STEP)).max(0.0);
            for (v, &band) in self.bands.iter_mut().zip(&BANDS) {
                let goal =
                    calm::BAND_REST + calm::BAND_SHARE * (rows.at(band, second) - calm::BAND_REST);
                near(v, goal, calm::BAND_UP, calm::BAND_DOWN);
            }
            let glow = 0.90 + 0.14 * rows.at(Row::Loudness, second);
            near(&mut self.glow, glow, calm::SWELL_UP, calm::SWELL_DOWN);
            let bass = rows.at(Row::Bass, second);
            near(&mut self.swell, bass, calm::SWELL_UP, calm::SWELL_DOWN);
        }
    }

    /// One picture on. True while something still moves.
    pub fn follow(&mut self, tick: &Tick, calm: f32, floor: [f32; 3]) -> bool {
        let Inputs {
            song,
            clock,
            layout,
            hand,
            press,
            ..
        } = &*tick.inputs;
        let (still, playing) = (layout.still, clock.playing);
        let first = self.last.is_none();
        let at_once = first || still;
        let dt = tick.dt;

        let row = |row| match &song.rows {
            Some(rows) if playing && !still => rows.at(row, tick.at),
            _ => 0.0,
        };
        let mut moves = false;
        let mut follow = |v: &mut f32, goal: f32, up: f32, down: f32| {
            let slow = if goal > *v { up } else { down };
            *v = if at_once {
                goal
            } else {
                goal + (*v - goal) * (-dt / slow).exp()
            };
            moves |= (*v - goal).abs() > NEAR;
        };
        // While the song plays the light moves slowly and by little. Pause and resume are as quick
        // as ever.
        let hears = playing && !still && song.rows.is_some();
        let (up, down, swell_up, swell_down) = if hears {
            (
                calm::BAND_UP,
                calm::BAND_DOWN,
                calm::SWELL_UP,
                calm::SWELL_DOWN,
            )
        } else {
            (0.045, 0.26, 0.07, 0.34)
        };
        for (v, &band) in self.bands.iter_mut().zip(&BANDS) {
            let goal = if still {
                calm::BAND_REST
            } else if hears {
                calm::BAND_REST + calm::BAND_SHARE * (row(band) - calm::BAND_REST)
            } else {
                0.0
            };
            follow(v, goal, up, down);
        }
        let glow = match (still, playing) {
            (true, _) => 0.90 + 0.14 * 0.8,
            (false, true) => 0.90 + 0.14 * row(Row::Loudness),
            (false, false) => 0.86,
        };
        let (glow_up, glow_down) = if hears {
            (calm::SWELL_UP, calm::SWELL_DOWN)
        } else {
            (0.5, 0.7)
        };
        follow(&mut self.glow, glow, glow_up, glow_down);
        follow(
            &mut self.foot,
            if layout.awake { 0.46 } else { 0.80 },
            0.5,
            0.5,
        );
        follow(&mut self.swell, row(Row::Bass), swell_up, swell_down);
        // A wall that opens in the middle of a song is as if it had been there all along.
        if first
            && hears
            && let Some(rows) = &song.rows
        {
            self.recall(rows, tick.at);
        }

        // The lamp crosses the wall once in a record, and leans towards the hand.
        let along = if song.length > 0.0 {
            (tick.at / song.length) as f32
        } else {
            0.0
        };
        let (nth, count) = song.place;
        let share = (nth as f32 + along) / count.max(1) as f32;
        let [w, h] = layout.size;
        let home = [mix(0.10, 0.90, share.clamp(0.0, 1.0)) * w, -0.04 * h];
        let touch = [hand, press]
            .into_iter()
            .flatten()
            .max_by_key(|touch| touch.when)
            .filter(|touch| tick.now.saturating_duration_since(touch.when) < HAND);
        let (goal, slow) = match touch {
            Some(touch) => (
                [0, 1].map(|i| mix(home[i], touch.at[i], calm::LEAN)),
                calm::LEAN_TIME,
            ),
            None => (home, calm::HOME_TIME),
        };
        let stay = if at_once { 0.0 } else { (-dt / slow).exp() };
        self.lamp = [0, 1].map(|i| goal[i] + (self.lamp[i] - goal[i]) * stay);
        // It has to go home when the hand has rested, so nothing sleeps before that.
        moves |= touch.is_some();
        moves |= (self.lamp[0] - goal[0]).hypot(self.lamp[1] - goal[1]) > CLOSE;

        // What another song brings goes over softly. Another window is there at once.
        let now = (song.key, layout.sleeve, layout.size);
        let (another, window) = self.last.map_or((false, true), |last| {
            ((last.0, last.1) != (now.0, now.1), last.2 != now.2)
        });
        self.last = Some(now);
        self.since = if another && !window {
            0.0
        } else {
            self.since + dt
        };
        let has = layout.words.w > 0.0 && layout.words.h > 0.0;
        let words = if has {
            numbers(layout.words)
        } else {
            self.shade.to
        };
        let tone = [calm, floor[0], floor[1], floor[2]];
        if at_once || window {
            self.hang = Glide::at(numbers(layout.sleeve));
            self.shade = Glide::at(words);
        } else if self.dim.now == [0.0] {
            self.shade = Glide::at(words);
        }
        if at_once {
            self.tone = Glide::at(tone);
            self.dim = Glide::at([f32::from(has)]);
        }
        moves |= self.tone.go(tone, dt);
        moves |= self.hang.go(numbers(layout.sleeve), dt);
        moves |= self.shade.go(words, dt);
        moves |= self.dim.go([f32::from(has)], dt);
        [self.calm, self.floor[0], self.floor[1], self.floor[2]] = self.tone.now;
        (self.sleeve, self.words) = (rect(self.hang.now), rect(self.shade.now));
        [self.quiet] = self.dim.now;
        self.there = layout.there;
        self.skip = self.since >= CROSSING && self.hang.now == self.hang.to && layout.there >= 1.0;
        moves || !self.skip
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use phlow_audio::{RowsBuilder, StreamSpec};

    use super::*;
    use crate::{Clock, Cover, Layout, Song, Touch};

    /// Five quiet seconds, then all of a sudden loud.
    fn sudden() -> Arc<SongRows> {
        let rate = 24_000;
        let mut builder = RowsBuilder::new(StreamSpec { rate, channels: 1 });
        let tone = |i: u32| {
            let t = f64::from(i) / f64::from(rate);
            let loud = if t < 5.0 { 0.002 } else { 0.9 };
            let tau = std::f64::consts::TAU;
            let kick = (-9.0 * (t % 0.5)).exp() * (t * 55.0 * tau).sin();
            let hat = (-30.0 * (t % 0.25)).exp() * (t * 7000.0 * tau).sin();
            (loud * (kick + 0.4 * hat + 0.2 * (t * 500.0 * tau).sin())) as f32 * 0.6
        };
        builder.feed(&(0..rate * 25).map(tone).collect::<Vec<_>>());
        Arc::new(builder.finish().expect("a song"))
    }

    fn tick(at: f64, dt: f32, hand: Option<Touch>, now: Instant, rows: &Arc<SongRows>) -> Tick {
        let layout = Layout {
            size: [1000.0, 700.0],
            scale: 1.0,
            sleeve: Rect {
                x: 300.0,
                y: 100.0,
                w: 400.0,
                h: 400.0,
            },
            words: Rect::default(),
            bar: 590.0,
            awake: true,
            still: false,
            flat: false,
            covered: false,
            there: 1.0,
        };
        let song = Song {
            key: 1,
            record: "a".into(),
            seed: "b".into(),
            cover: Arc::new(Cover::plain([90, 40, 30])),
            rows: Some(rows.clone()),
            length: 25.0,
            place: (0, 1),
        };
        let inputs = Inputs {
            song: Arc::new(song),
            next: None,
            clock: Clock {
                position: at,
                at: now,
                playing: true,
            },
            layout,
            hand,
            press: None,
            every: Duration::ZERO,
            quality: 1.0,
        };
        Tick {
            inputs: Arc::new(inputs),
            stirs: 1,
            changed: true,
            now,
            dt,
            at,
        }
    }

    #[test]
    fn no_part_of_the_light_pulses() {
        let rows = sudden();
        let now = Instant::now();
        let mut room = Room::new();
        room.follow(&tick(0.0, 0.0, None, now, &rows), 0.5, [0.1; 3]);
        let mut seen = Vec::new();
        for i in 1..=60 * 24 {
            let at = f64::from(i) / 60.0;
            room.follow(&tick(at, 1.0 / 60.0, None, now, &rows), 0.5, [0.1; 3]);
            seen.push((room.bands, room.glow, room.swell));
        }
        // A quarter of a second apart.
        for (a, b) in seen.iter().zip(&seen[15..]) {
            for (a, b) in a.0.iter().zip(b.0) {
                assert!((a - b).abs() <= 0.05, "a band went from {a} to {b}");
            }
            assert!((a.1 - b.1).abs() <= 0.012, "glow {} to {}", a.1, b.1);
            assert!((a.2 - b.2).abs() <= 0.09, "swell {} to {}", a.2, b.2);
        }
        // It does follow: the loud part is brighter.
        let last = seen.last().unwrap();
        assert!(last.1 > seen[4 * 60].1 + 0.03 && last.2 > seen[4 * 60].2 + 0.15);
    }

    #[test]
    fn the_lamp_leans_a_little_and_slowly() {
        let rows = sudden();
        let start = Instant::now();
        let mut room = Room::new();
        room.follow(&tick(6.0, 0.0, None, start, &rows), 0.5, [0.1; 3]);
        let home = room.lamp;
        let hand = Some(Touch {
            at: [900.0, 600.0],
            when: start,
        });
        let mut after = |seconds: f32| {
            room.follow(&tick(6.0, seconds, hand, start, &rows), 0.5, [0.1; 3]);
            (room.lamp[0] - home[0]) / (900.0 - home[0])
        };
        assert!(after(0.25) < 0.04);
        assert!((after(60.0) - calm::LEAN).abs() < 1e-3);
    }
}

//! From one song or record to the next: which cover is in front, the colours, the far shore, the
//! evening and the light.

use std::f32::consts::PI;

use super::day::Day;
use crate::colour::{ease, mix};

/// Seconds of a passage of covers and colours.
const TURN: f32 = 1.7;
/// Seconds of a passage of the shore and the evening.
const SHORE: f32 = 2.2;
/// Seconds in which the light goes out, and in which it comes back.
const OUT: f32 = 0.7;
const BACK: f32 = 1.6;
/// The light's time constant behind its place in the song, in seconds.
const FOLLOW: f32 = 0.45;
/// How far the clouds hurry between two songs.
const HURRY: f32 = 46.0;

pub(super) struct Change {
    /// 0 to 1, from the cover behind to the one in front.
    turn: f32,
    /// `ease(turn)` when the colours last set out.
    start: f32,
    front: usize,
    /// How much of the fog a passage has, where the colours set out and where they go. A new copy
    /// of the same record's cover brings none.
    fog_from: f32,
    fog_to: f32,
    from: Day,
    to: Day,
    shore_from: Vec<f32>,
    shore_to: Vec<f32>,
    coast: f32,
    dusk_from: f32,
    dusk_to: f32,
    /// Of the clouds between two songs, 0 to 1.
    hurry: f32,
    place: f32,
    on: f32,
    /// The light is going out, to stand somewhere else.
    leaving: bool,
}

impl Change {
    /// Settled, without a passage.
    pub fn new(day: Day, coast: Vec<f32>, dusk: f32, light: f32) -> Self {
        Self {
            turn: 1.0,
            start: 0.0,
            front: 0,
            fog_from: 0.0,
            fog_to: 0.0,
            from: day,
            to: day,
            shore_from: coast.clone(),
            shore_to: coast,
            coast: 1.0,
            dusk_from: dusk,
            dusk_to: dusk,
            hurry: 1.0,
            place: light,
            on: 1.0,
            leaving: false,
        }
    }

    /// Returns the slot, 0 or 1, that the cover goes into: the less visible one. `other`: it is
    /// that of another record.
    pub fn record(&mut self, day: Day, other: bool) -> usize {
        let shown = self.day();
        // Fog that is there stays.
        let fog = self.fog();
        self.fog_to = if other || self.turn < 1.0 && self.fog_to > 0.0 {
            1.0
        } else {
            0.0
        };
        self.fog_from = if self.turn < 1.0 { fog } else { self.fog_to };
        if self.turn >= 0.5 {
            self.front = 1 - self.front;
            self.turn = 1.0 - self.turn;
        }
        self.start = ease(self.turn);
        self.from = shown;
        self.to = day;
        self.front
    }

    /// Another song: the light sets and rises again.
    pub fn song(&mut self, coast: Vec<f32>, dusk: f32) {
        self.shore(coast);
        self.dusk_to = dusk;
        self.hurry = 0.0;
        self.leaving = true;
    }

    /// The rows of the same song arrived.
    pub fn shore(&mut self, coast: Vec<f32>) {
        let t = ease(self.coast);
        let shown = self
            .shore_from
            .iter()
            .zip(&self.shore_to)
            .map(|(a, b)| mix(*a, *b, t));
        self.shore_from = shown.collect();
        self.shore_to = coast;
        self.dusk_from = self.dusk();
        self.coast = 0.0;
    }

    /// Returns how far the clouds hurry.
    pub fn advance(&mut self, dt: f32, light: f32) -> f32 {
        self.turn = (self.turn + dt / TURN).min(1.0);
        self.coast = (self.coast + dt / SHORE).min(1.0);
        let before = ease(self.hurry);
        self.hurry = (self.hurry + dt / SHORE).min(1.0);
        if self.leaving {
            self.on -= dt / OUT;
            if self.on <= 0.0 {
                self.on = 0.0;
                self.place = light;
                self.leaving = false;
            }
        } else {
            self.on = (self.on + dt / BACK).min(1.0);
            self.place += (light - self.place) * (1.0 - (-dt / FOLLOW).exp());
        }
        (ease(self.hurry) - before) * HURRY
    }

    /// All at its end, for reduced motion.
    pub fn finish(&mut self, light: f32) {
        self.turn = 1.0;
        self.coast = 1.0;
        self.hurry = 1.0;
        self.place = light;
        self.on = 1.0;
        self.leaving = false;
    }

    /// The slot of the cover in front.
    pub fn front(&self) -> usize {
        self.front
    }

    /// The weight of the other one.
    pub fn back(&self) -> f32 {
        1.0 - ease(self.turn)
    }

    /// 0 to 1, how far the colours have come since they last set out.
    fn way(&self) -> f32 {
        (ease(self.turn) - self.start) / (1.0 - self.start)
    }

    pub fn day(&self) -> Day {
        self.from.mix(&self.to, self.way())
    }

    fn fog(&self) -> f32 {
        mix(self.fog_from, self.fog_to, self.way())
    }

    /// The fog that hides the middle of a passage.
    pub fn veil(&self) -> f32 {
        if self.turn < 1.0 {
            0.55 * self.fog() * (PI * ease(self.turn)).sin()
        } else {
            0.0
        }
    }

    pub fn dusk(&self) -> f32 {
        mix(self.dusk_from, self.dusk_to, ease(self.coast))
    }

    /// From, to, and how far.
    pub fn shores(&self) -> (&[f32], &[f32], f32) {
        (&self.shore_from, &self.shore_to, ease(self.coast))
    }

    /// Where the light stands, 0 to 1 along the song, and how bright it is.
    pub fn light(&self) -> (f32, f32) {
        (self.place, ease(self.on))
    }

    /// The sky has to be drawn for each picture.
    pub fn quick(&self, light: f32, length: f64) -> bool {
        // A playing song stays this far ahead of the light.
        let trail = FOLLOW / length.max(1.0) as f32;
        self.passing() || (light - self.place).abs() > 0.004 + trail
    }

    pub fn rests(&self, light: f32) -> bool {
        !self.passing() && (light - self.place).abs() <= 0.0004
    }

    fn passing(&self) -> bool {
        self.turn < 1.0 || self.coast < 1.0 || self.leaving || self.on < 1.0
    }
}

/// How late in the evening the `n`th of so many songs on a record is, from 0.
pub(super) fn dusk(place: (usize, usize)) -> f32 {
    let (n, of) = place;
    ease(n as f32 / (of.max(8) - 1) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    fn day(v: f32) -> Day {
        Day {
            night: v,
            zenith: [v; 3],
            horizon: [v * 2.0; 3],
            late: [v; 3],
            sun: [v; 3],
            deep: [v; 3],
            shade: [v; 3],
        }
    }

    fn settled(light: f32) -> Change {
        Change::new(day(0.1), vec![0.0; 480], 0.0, light)
    }

    fn run(change: &mut Change, seconds: f32, light: f32) -> f32 {
        (0..(seconds / DT).round() as usize)
            .map(|_| change.advance(DT, light))
            .sum()
    }

    fn near(got: f32, want: f32, within: f32) {
        assert!((got - want).abs() <= within, "{got} is not {want}");
    }

    #[test]
    fn an_album_darkens() {
        for (place, want) in [
            ((0, 8), 0.0),
            ((2, 3), 0.1983),
            ((9, 10), 1.0),
            ((0, 1), 0.0),
            ((6, 12), 0.568),
        ] {
            near(dusk(place), want, 0.001);
        }
    }

    #[test]
    fn a_change_within_a_change_does_not_jump() {
        for (turn, again, weight) in [(0.3, true, 0.784), (0.8, false, 0.896)] {
            let mut change = settled(0.5);
            let slot = change.record(day(0.5), true);
            change.advance(turn * TURN, 0.5);
            // The cover that shows the most: the other one at .3, the front one at .8.
            let (stays, before) = if again {
                (1 - slot, change.back())
            } else {
                (slot, 1.0 - change.back())
            };
            near(before, weight, 0.001);
            let (veil, shown) = (change.veil(), change.day());

            let next = change.record(day(0.9), true);
            assert_eq!(next, 1 - stays);
            near(change.back(), weight, 0.001);
            near(change.veil(), veil, 1e-5);
            near(change.day().night, shown.night, 1e-5);
            near(change.day().horizon[0], shown.horizon[0], 1e-5);

            run(&mut change, TURN, 0.5);
            near(change.back(), 0.0, 1e-5);
            near(change.day().night, 0.9, 1e-5);
            assert_eq!(change.veil(), 0.0);
        }
    }

    #[test]
    fn another_copy_of_a_cover_brings_no_fog() {
        let mut change = settled(0.5);
        change.record(day(0.5), false);
        for _ in 0..51 {
            change.advance(DT, 0.5);
            assert_eq!(change.veil(), 0.0);
        }
        // Another record on the way: the fog rises from nothing.
        change.record(day(0.9), true);
        assert!(change.veil() < 1e-5, "{}", change.veil());
        run(&mut change, 0.3, 0.5);
        let fog = change.veil();
        assert!(fog > 0.1, "{fog}");
        // And stays when a better copy of that cover comes.
        change.record(day(0.8), false);
        near(change.veil(), fog, 1e-5);
        run(&mut change, TURN, 0.5);
        assert_eq!(change.veil(), 0.0);
    }

    #[test]
    fn the_light_moves_only_while_it_is_out() {
        let mut change = settled(0.9);
        change.song(vec![0.0; 480], 0.0);
        for _ in 0..144 {
            change.advance(DT, 0.0);
            let (place, bright) = change.light();
            assert!(
                bright == 0.0 || place == 0.9 || place == 0.0,
                "{place} at {bright}"
            );
        }
        assert_eq!(change.light(), (0.0, 1.0));
    }

    #[test]
    fn a_seek_glides() {
        let mut change = settled(0.1);
        let mut place = 0.1;
        for goal in [0.6, 0.2] {
            for _ in 0..240 {
                change.advance(DT, goal);
                assert!((change.light().0 - place).abs() <= 0.02);
                place = change.light().0;
            }
            assert!(change.rests(goal));
        }
    }

    #[test]
    fn a_short_song_leaves_the_sky_its_pace() {
        let mut change = settled(0.0);
        for i in 1..=600 {
            let light = i as f32 * DT / 60.0;
            change.advance(DT, light);
            assert!(!change.quick(light, 60.0), "picture {i}");
        }
        change.advance(DT, 40.0 / 60.0);
        assert!(change.quick(40.0 / 60.0, 60.0));
    }

    #[test]
    fn rows_that_come_late_only_raise_the_shore() {
        let mut change = settled(0.3);
        change.shore(vec![1.0; 480]);
        for _ in 0..150 {
            assert_eq!(change.advance(DT, 0.3), 0.0);
            assert_eq!(change.light(), (0.3, 1.0));
        }
        let (_, to, far) = change.shores();
        assert_eq!((to[0], far), (1.0, 1.0));

        change.song(vec![0.5; 480], 1.0);
        near(run(&mut change, 1.0, 0.0), 46.0 * ease(1.0 / SHORE), 0.01);
        // Rows that arrive on the way leave the clouds their hurry.
        change.shore(vec![1.0; 480]);
        near(
            run(&mut change, 3.0, 0.0),
            46.0 * (1.0 - ease(1.0 / SHORE)),
            0.01,
        );
        near(change.dusk(), 1.0, 1e-5);
    }
}

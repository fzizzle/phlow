//! How calm the wall is: every speed and strength of motion, together. The looks are elsewhere.
//! "A little slower still" is a change here and nowhere else. The pace of the strokes is also in
//! `reference/planner.cjs`, which has to say the same.

/// Seconds between two strokes, at least, where the song is loud and where it is quiet. What one
/// sees: one new stroke in about two seconds, or in four to six.
pub(super) const GAP: [f64; 2] = [1.8, 4.0];
/// And so much of that in a driving song and in a still one.
pub(super) const GAP_CALM: [f64; 2] = [0.9, 1.15];
/// Where nothing starts, a slow stroke after so long, then every so often, the dice adding to it.
pub(super) const FILL_AFTER: f64 = 8.0;
pub(super) const FILL_EVERY: f64 = 5.0;
pub(super) const FILL_SPREAD: f64 = 1.6;
/// Seconds in which a stroke is laid, before a quiet song makes it up to 1.4 times longer. The
/// longest, so made longer, stays under `course::LONGEST`.
pub(super) const LASTS: [f64; 2] = [2.5, 4.25];
/// How softly a stroke starts and ends: 0 is an even pace, 1 is at rest at both ends.
pub(super) const SOFT_STROKE: f32 = 0.75;
/// Seconds in which paint that is missing comes in: after the scene opens, when the song is
/// measured and after a jump ahead.
pub(super) const CATCH: f32 = 5.0;

/// Seconds in which the six bands of the light rise and fall with the music.
pub(super) const BAND_UP: f32 = 2.5;
pub(super) const BAND_DOWN: f32 = 5.0;
/// They move so much of the way from the band's usual value, which stays as it was.
pub(super) const BAND_SHARE: f32 = 0.5;
pub(super) const BAND_REST: f32 = 0.3;
/// Seconds of the swell of the paint and of the glow of the lamp.
pub(super) const SWELL_UP: f32 = 3.0;
pub(super) const SWELL_DOWN: f32 = 5.0;
/// How far the lamp leans towards the hand, the seconds in which it does, and in which it is home.
pub(super) const LEAN: f32 = 0.3;
pub(super) const LEAN_TIME: f32 = 2.5;
pub(super) const HOME_TIME: f32 = 1.7;

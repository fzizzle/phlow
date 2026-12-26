//! How calm the lake is: every speed and strength of motion, together. The looks are elsewhere.
//! "A little slower still" is a change here and nowhere else.

/// Seconds between two falls of drops from the music, at least, and how much longer the dice may
/// make it. What one sees: a single drop now and then, never a shower.
pub(super) const DROP_WAIT: f32 = 6.0;
pub(super) const DROP_SPREAD: f32 = 4.0;
/// A drop's ring: heights of the water a second, and seconds until it is gone. Speed times life
/// is the reach, so keep that at about 2 when changing one of them.
pub(super) const RING_SPEED: f32 = 0.28;
pub(super) const RING_LIFE: f32 = 7.0;

/// Rings from the sleeve: waves a second in quiet and in loud weather. They move most of the
/// water, and their height is what one sees of them.
pub(super) const WAVES: [f32; 2] = [0.24, 0.38];
pub(super) const RING_STRENGTH: f32 = 0.05;
/// How fast they travel over the water, in units of the lake a second.
pub(super) const TRAVEL: f32 = 1.8;
/// Seconds in which the push behind them follows the sound, up and down.
pub(super) const PUSH_UP: f32 = 0.7;
pub(super) const PUSH_DOWN: f32 = 2.5;

/// The wind: how fast the small waves wander, at rest and more in a storm.
pub(super) const BLOW: f64 = 0.20;
pub(super) const BLOW_STORM: f64 = 0.25;
/// The clouds, the same way.
pub(super) const DRIFT: f64 = 0.5;
pub(super) const DRIFT_STORM: f64 = 0.4;
/// Roughness of the water by the wind, in quiet and in loud music.
pub(super) const CHOP: [f32; 2] = [0.22, 0.70];
/// How much the reflection of the cover is broken up.
pub(super) const SWELL: [f32; 2] = [0.10, 0.50];

/// Seconds in which the glow of the cover grows and fades.
pub(super) const BREATH_IN: f32 = 2.0;
pub(super) const BREATH_OUT: f32 = 4.0;
/// Seconds in which the weather follows the song.
pub(super) const WEATHER: f32 = 6.0;

/// The constants that the shader reads.
pub(super) fn shader() -> String {
    format!(
        "const RING_SPEED = {RING_SPEED:?};\nconst RING_LIFE = {RING_LIFE:?};\n\
         const TRAVEL = {TRAVEL:?};\nconst SIGNAL = {}.0;\nconst SIGNAL_RATE = {}.0;\n",
        super::water::SIGNAL,
        super::water::SIGNAL_RATE
    )
}

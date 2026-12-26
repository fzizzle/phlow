//! The scenes of the listening screen: what a view hands to the app, and the tools the scenes
//! share. Nothing here knows GPUI. The app writes what a scene has to know into a [`Feed`].

// The tests of private parts share the tools of the others.
#[cfg(test)]
extern crate self as phlow_scenes;
#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;

use std::sync::Arc;
use std::time::Duration;

pub mod clock;
pub mod colour;
pub mod counterpoint;
pub mod cover;
pub mod feed;
pub mod kit;
pub mod pace;
pub mod painted_wall;
pub mod plain;
mod prepares;
pub mod still_water;

pub use clock::Clock;
pub use cover::Cover;
pub use feed::{Beat, Feed, Inputs, Layout, Rect, Song, Tick, Touch};
pub use pace::{Pace, Step};
pub use plain::PLAIN;

/// One listening view, as the app needs to know it.
pub struct Scene {
    pub build: fn(Arc<Feed>) -> Arc<phlow_live::Build>,
    /// Where the sleeve and the words stand. Pure.
    pub place: fn(&Space) -> Place,
    /// Of the sleeve, to another cover.
    pub fade: Duration,
    /// A press on the sleeve plays and pauses.
    pub button: bool,
    /// It follows the pointer; otherwise it hears presses only.
    pub hand: bool,
    /// It draws the cover itself and needs [`Cover::picture`].
    pub picture: bool,
    /// The sleeve has a fine light line at its top and a dark one at its foot.
    pub edge: bool,
    /// Refreshes a picture on screens above 100 Hz: 2, or 3 to save power.
    pub above_100: u32,
}

/// What there is to stand in, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Space {
    pub size: [f32; 2],
    /// The top of the playbar.
    pub bar: f32,
    /// Of the cover, width over height.
    pub ratio: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub sleeve: Rect,
    pub words: Words,
}

/// The box for the lines, and how they are set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Words {
    pub at: Rect,
    pub stand: Stand,
    pub centred: bool,
    /// Type sizes.
    pub title: f32,
    /// For a title of more than 14 letters, and of more than 25.
    pub long: [f32; 2],
    pub credit: f32,
    /// Adds the album after the artist.
    pub album: bool,
    /// Shows the words only while the bar is away.
    pub resting: bool,
    /// The artist's opacity.
    pub artist: f32,
    /// At a song change the old words go in this time, then the new ones come in it.
    pub swap: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stand {
    Top,
    Middle,
    Bottom,
}

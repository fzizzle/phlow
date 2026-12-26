//! Everything about a song that is worked out once, away from the window's thread.

use std::sync::Arc;

use super::palette::{Palette, rgb};
use super::strokes::{Heard, Plan, Stroke, Wall, ground, song as plan};
use crate::{Cover, Song};

pub(crate) struct Prepared {
    pub key: u64,
    pub record: Arc<str>,
    pub cover: Arc<Cover>,
    pub wall: Wall,
    /// The bare wall, encoded sRGB.
    pub base: [f32; 3],
    /// The darkest the wall may get.
    pub floor: [f32; 3],
    pub ground: Vec<Stroke>,
    pub plan: Plan,
}

/// `wall` is `Wall::new` with this song's own ratio. The songs that are kept are of no use here.
pub(crate) fn prepare(song: &Arc<Song>, wall: &Wall, _kept: &[Arc<Prepared>]) -> Prepared {
    let palette = Palette::read(&song.cover.grid);
    let base = palette.pigment(palette.mean);
    Prepared {
        key: song.key,
        record: song.record.clone(),
        cover: song.cover.clone(),
        wall: *wall,
        base: rgb(base),
        floor: rgb([0.17, base[1], base[2]]),
        ground: ground(&song.record, &palette, wall),
        plan: match &song.rows {
            Some(rows) => {
                let heard = Heard::of(rows);
                plan(
                    &song.seed,
                    &song.record,
                    song.place.0,
                    song.length,
                    &heard,
                    &palette,
                    wall,
                )
            }
            None => Plan {
                strokes: Vec::new(),
                calm: 1.0,
            },
        },
    }
}

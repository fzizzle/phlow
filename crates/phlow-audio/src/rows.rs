//! What a song sounds like along its length, for pictures of it: ten rows of values, 60 a
//! second, measured once from the whole song.

mod measure;
mod parts;

pub use measure::RowsBuilder;

/// Values a second in each row.
pub const ROWS_PER_SECOND: u32 = 60;
/// Points of the shape.
const SHAPE: usize = 480;

/// What a row tells. The bands and the onset are relative to the loudest of their song.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// 0 is -60 dB or less, 1 is full scale.
    Loudness,
    /// 20 to 60 Hz.
    Sub,
    /// 60 to 160 Hz.
    Bass,
    /// 160 to 500 Hz.
    LowMid,
    /// 500 to 2000 Hz.
    Mid,
    /// 2000 to 6000 Hz.
    Presence,
    /// 6000 to 16,000 Hz.
    Air,
    /// How strongly something new begins.
    Onset,
    /// The middle of the spectrum: 0 is 60 Hz, 1 is 12 kHz, in equal steps an octave.
    Brightness,
    /// 0 is mono. 1 is at least as much difference between the sides as sound in the middle.
    Width,
}

impl Row {
    pub const ALL: [Self; 10] = [
        Self::Loudness,
        Self::Sub,
        Self::Bass,
        Self::LowMid,
        Self::Mid,
        Self::Presence,
        Self::Air,
        Self::Onset,
        Self::Brightness,
        Self::Width,
    ];
}

/// The measured rows of a whole song. They never change.
pub struct SongRows {
    /// The rows one after another, in the order of `Row`.
    data: Box<[u8]>,
    frames: usize,
    shape: Box<[f32]>,
    parts: Box<[f32]>,
}

impl SongRows {
    pub fn frames(&self) -> usize {
        self.frames
    }

    pub fn seconds(&self) -> f32 {
        self.frames as f32 / ROWS_PER_SECOND as f32
    }

    pub fn row(&self, row: Row) -> &[u8] {
        &self.data[row as usize * self.frames..][..self.frames]
    }

    /// 0 to 1, mixed between two values, held at both ends of the song.
    pub fn at(&self, row: Row, seconds: f64) -> f32 {
        let row = self.row(row);
        let last = row.len() - 1;
        let x = (seconds * f64::from(ROWS_PER_SECOND)).max(0.0).min(last as f64);
        let i = x as usize;
        let (a, b) = (f32::from(row[i]), f32::from(row[(i + 1).min(last)]));
        (a + (b - a) * (x - i as f64) as f32) / 255.0
    }

    /// 480 heights along the song, the largest 1.
    pub fn shape(&self) -> &[f32] {
        &self.shape
    }

    /// Where its parts start, in seconds. The first is 0.
    pub fn parts(&self) -> &[f32] {
        &self.parts
    }
}

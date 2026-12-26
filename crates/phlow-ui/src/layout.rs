//! Responsive viewport geometry ported from the glass design draft (`layout()`).
//! All quantities are in logical pixels.

use crate::header::Rect;

/// Logical width at or above which the wide layout is used.
pub const WIDE_BREAKPOINT: f32 = 900.0;

/// Logical height of the colour-strip + alphabet index band.
pub const INDEX_HEIGHT: f32 = 52.0;

const CAPTION_GAP: f32 = 16.0;
const SONGS_GAP: f32 = 8.0;
const SINGLE_RECORD_BOTTOM_GAP: f32 = 12.0;
const MAX_REFLECTION_HEIGHT: f32 = 44.0;
const WIDE_ART_TOP_TALL_THRESHOLD: f32 = 1100.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeClass {
    Compact,
    Wide,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub class: SizeClass,
    pub w: f32,
    pub h: f32,
    pub cover: f32,
    pub art_top: f32,
    pub reading: f32,
    pub cap_top: f32,
    pub cap_h: f32,
    pub title_line: f32,
    pub song_top: f32,
    pub song_h: f32,
    pub row: f32,
    pub index_top: f32,
    pub player_top: f32,
    pub player_w: f32,
    pub player_h: f32,
    pub ref_h: f32,
    /// How much more a list or a page over the player deck leaves free above it.
    pub apart: f32,
}

/// Keep controls below the native window buttons and drag region. The
/// background and Listening artwork still extend to the top of the window.
pub(crate) const DRAG_HEIGHT: f32 = if cfg!(target_os = "macos") { 32.0 } else { 0.0 };

impl Frame {
    /// Header top inset in logical pixels.
    pub fn header_top(&self) -> f32 {
        DRAG_HEIGHT.max(match self.class {
            SizeClass::Compact => 12.0,
            SizeClass::Wide => 20.0,
        })
    }

    /// Header horizontal side inset in logical pixels.
    pub fn header_inset(&self) -> f32 {
        match self.class {
            SizeClass::Compact => 16.0,
            SizeClass::Wide => 32.0,
        }
    }

    /// Square side length of header icon buttons in logical pixels.
    pub fn header_button(&self) -> f32 {
        match self.class {
            SizeClass::Compact => 40.0,
            SizeClass::Wide => 42.0,
        }
    }

    /// Height of the artist line inside the caption.
    pub fn artist_line(&self) -> f32 {
        self.cap_h - self.title_line
    }

    /// Vertical gap between the bottom of the song list and the top of the index.
    pub fn index_gap_above(&self) -> f32 {
        match self.class {
            SizeClass::Compact => 12.0,
            SizeClass::Wide => 16.0,
        }
    }

    /// Vertical gap between the bottom of the index and the top of the player deck.
    pub fn index_gap_below(&self) -> f32 {
        match self.class {
            SizeClass::Compact => 12.0,
            SizeClass::Wide => 24.0,
        }
    }

    /// Vertical gap between the bottom of the player deck and the bottom of the viewport.
    pub fn player_bottom_gap(&self) -> f32 {
        match self.class {
            SizeClass::Compact => 12.0,
            SizeClass::Wide => 24.0,
        }
    }

    /// Song viewport height when `record_count` records are in scope.
    /// With one record (or none), the index is hidden and songs extend to 12 over the deck.
    pub fn song_h_for_records(&self, record_count: usize) -> f32 {
        if record_count <= 1 {
            (self.player_top - self.apart - SINGLE_RECORD_BOTTOM_GAP - self.song_top).max(self.row)
        } else {
            self.song_h
        }
    }

    /// True on unusually short windows where even a single song row extends past `index_top - upper_gap`,
    /// signalling that the content above the fixed player deck should scroll vertically.
    pub fn content_scrolls(&self) -> bool {
        self.song_top + self.song_h > self.index_top - self.index_gap_above()
    }
}

/// Classify a viewport width into `Compact` (`w < 900`) or `Wide` (`w >= 900`).
pub fn size_class(w: f32) -> SizeClass {
    if w >= WIDE_BREAKPOINT {
        SizeClass::Wide
    } else {
        SizeClass::Compact
    }
}

/// Compute the logical-pixel layout frame for a viewport of size `(w, h)`.
pub fn frame(w: f32, h: f32) -> Frame {
    frame_over(w, h, 0.0)
}

/// The same with `foot` more pixels left free under the player deck. What is above the deck
/// moves up with it.
pub fn frame_over(w: f32, h: f32, foot: f32) -> Frame {
    frame_apart(w, h, foot, 0.0, 0.0)
}

/// The same with `lift` more pixels between the deck and the index, which the list above gives,
/// and `apart` more between the deck and what stands there without the index.
pub fn frame_apart(w: f32, h: f32, foot: f32, lift: f32, apart: f32) -> Frame {
    let class = size_class(w);
    let wide = class == SizeClass::Wide;

    let (player_w, player_h, bottom_gap) = if wide {
        ((w - 64.0).clamp(0.0, 1216.0), 80.0, 24.0)
    } else {
        ((w - 24.0).clamp(0.0, 600.0), 96.0, 12.0)
    };
    let player_top = h - bottom_gap - player_h - foot;

    let (
        reading,
        mut cover,
        min_cover,
        art_top,
        title_line,
        artist_line,
        row,
        upper_gap,
        lower_gap,
    ) = if wide {
        let reading = (w - 96.0).clamp(0.0, 880.0);
        let raw_c = (0.32 * w).min(0.44 * h).min(h - foot - 548.0);
        let cover = raw_c.clamp(180.0, 660.0).round();
        let art_top = if h > WIDE_ART_TOP_TALL_THRESHOLD {
            72.0 + (0.03 * h).round()
        } else {
            72.0
        };
        (reading, cover, 88.0, art_top, 40.0, 22.0, 40.0, 16.0, 24.0)
    } else {
        let reading = (w - 32.0).clamp(0.0, 560.0);
        let raw_c = (0.676 * w).min(0.40 * h).min(h - foot - 484.0);
        let cover = raw_c.clamp(144.0, 420.0).round();
        let (top, row) = if h < 640.0 { (64.0, 40.0) } else { (76.0, 48.0) };
        (reading, cover, 88.0, top, 30.0, 19.0, row, 12.0, 12.0)
    };

    // Up to 48 points of navigation and a small gap below the drag region. Where there is
    // height for it, a narrow window has a line about an import in that gap too, and in a low
    // one there is just room for its words.
    let below = match (wide, h >= 640.0) {
        (true, _) => 54.0,
        (false, true) => 64.0,
        (false, false) => 56.0,
    };
    let art_top = art_top.max(DRAG_HEIGHT + below);
    let index_top = player_top - lower_gap - lift - INDEX_HEIGHT;
    let cap_h = title_line + artist_line;

    // Prefer three complete songs plus the beginning of the next row.
    let need = art_top + cover + CAPTION_GAP + cap_h + SONGS_GAP + 3.0 * row + 10.0 + upper_gap;
    if need > index_top {
        cover = (cover - (need - index_top)).max(min_cover);
    }
    // Under a drag region the last song of the lowest windows would run into the deck,
    // whose band begins up to 14 px above `player_top`.
    let over = art_top + cover + CAPTION_GAP + cap_h + SONGS_GAP + row + 14.0 - player_top;
    if DRAG_HEIGHT > 0.0 && over > 0.0 {
        cover = (cover - over).max(56.0);
    }

    let ref_h = (0.10 * cover).round().min(MAX_REFLECTION_HEIGHT);
    let cap_top = art_top + cover + CAPTION_GAP;
    let song_top = cap_top + cap_h + SONGS_GAP;

    // Shrink the song viewport down to one scrollable row on unusually short windows before
    // allowing vertical scrolling of the content above the fixed player deck.
    let song_h = (index_top - upper_gap - song_top).max(row);

    Frame {
        class,
        w,
        h,
        cover,
        art_top,
        reading,
        cap_top,
        cap_h,
        title_line,
        song_top,
        song_h,
        row,
        index_top,
        player_top,
        player_w,
        player_h,
        ref_h,
        apart,
    }
}

/// Where each part of the album view goes, by element ID, with `records` albums
/// in scope: the stack, caption, song list, index and deck. One record needs no
/// index, so it has none and the song list takes its space.
pub fn mounts(f: &Frame, records: usize) -> Vec<(&'static str, Rect)> {
    let reading_x = (f.w - f.reading) / 2.0;
    let column = |y: f32, h: f32| Rect { x: reading_x, y, w: f.reading, h };
    let mut out = vec![
        ("mount-stack", Rect { x: 0.0, y: f.art_top, w: f.w, h: f.cover + f.ref_h }),
        ("mount-caption", column(f.cap_top, f.cap_h)),
        ("mount-inlay", column(f.song_top, f.song_h_for_records(records))),
    ];
    if records > 1 {
        out.push(("mount-index", column(f.index_top, INDEX_HEIGHT)));
    }
    out.push(("mount-deck", Rect { x: (f.w - f.player_w) / 2.0, y: f.player_top, w: f.player_w, h: f.player_h }));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_foot_moves_the_deck_up_and_all_above_it_makes_room() {
        for (w, h) in [(320.0, 400.0), (390.0, 844.0), (899.0, 700.0), (900.0, 600.0), (1440.0, 900.0), (3840.0, 2160.0)] {
            assert_eq!(frame(w, h), frame_over(w, h, 0.0));
            let (at_rest, up) = (frame(w, h), frame_over(w, h, 14.0));
            assert_eq!(up.player_top, at_rest.player_top - 14.0, "{w}x{h}");
            assert_eq!(up.index_top, at_rest.index_top - 14.0, "{w}x{h}");
            assert!(up.cover <= at_rest.cover && up.song_top <= at_rest.song_top, "{w}x{h}");
            assert!(up.content_scrolls() || up.song_top + up.song_h <= up.index_top - up.index_gap_above() + 0.01, "{w}x{h}");
            assert!(h < 700.0 || up.song_h >= 3.0 * up.row, "{w}x{h}");
        }
    }

    /// With the drawn playbar, which takes the most, however small the window is.
    #[test]
    fn a_drag_region_keeps_the_only_song_clear_of_the_deck() {
        for w in [320.0, 672.0, 899.0, 900.0, 1440.0] {
            for h in (400..=900).step_by(4) {
                let h = h as f32;
                let f = frame_over(w, h, crate::ribbon::foot(size_class(w)));
                // In flat a band begins this much over the bar.
                let clear = f.song_top + f.song_h <= crate::ribbon::place(&f).top - 8.0;
                // Without the region the lowest windows are left as they were.
                assert!(clear || DRAG_HEIGHT == 0.0 && h < 440.0, "{w}x{h}: {f:?}");
                assert!(f.cover >= 56.0, "{w}x{h}");
            }
        }
    }

    /// The line about an import is 20 px high and begins 3 px over the end of the header.
    #[test]
    fn the_note_under_a_narrow_header_ends_above_the_cover() {
        for w in [320.0, 400.0, 420.0, 640.0, 899.0] {
            for h in [640.0, 700.0, 880.0, 1400.0] {
                let f = frame(w, h);
                let header = crate::header::header_layout(&f, true).left;
                assert!(header.y + header.h + 17.0 <= f.art_top, "{w}x{h}");
            }
        }
    }
}

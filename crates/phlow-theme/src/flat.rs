//! Flat: solid colours instead of glass. The window takes the colour of the
//! record that is looked at, and the deck the colour of the one that is heard.
//! Everything on them is one ink, more or less of it.
//!
//! A sleeve gives its hue, and how much colour there is. How light a surface is
//! follows from the theme alone, within a narrow range, so that the one ink can
//! be read on whatever a cover brings.

use palette::{LinSrgb, Oklch, convert::FromColorUnclamped};

use crate::generate::{from_oklch, to_oklch};
use crate::{Rgba, Theme, Tokens, contrast};

const PAPER: Rgba = Rgba::new(1.0, 1.0, 1.0, 1.0);
const BLACK: Rgba = Rgba::new(0.0, 0.0, 0.0, 1.0);

/// What a surface makes of a sleeve.
struct Range {
    /// Lightness (OKLCH) for a black sleeve, and what a white one adds.
    light: (f32, f32),
    /// The most colour it takes.
    chroma: f32,
}

/// Under the records: quiet, so that no cover has to shout.
const PAGE: [Range; 2] =
    [Range { light: (0.235, 0.035), chroma: 0.055 }, Range { light: (0.925, 0.025), chroma: 0.032 }];
/// Under what is heard. It has the same ink on it, and is far enough from any
/// page to be told from it at a glance.
const DECK: [Range; 2] =
    [Range { light: (0.405, 0.025), chroma: 0.115 }, Range { light: (0.795, 0.025), chroma: 0.105 }];
/// What a sheet is lighter than the page it lies on.
const SHEET: f32 = 0.055;
/// A pale sleeve still shows, and a loud one does not shout: this chroma gives
/// most of the colour that there is.
const PALE: f32 = 0.045;
/// Below this a colour is grey to the eye.
const GREY: f32 = 0.035;

/// Ink of what lies under words: pointed at, selected, and pressed.
pub const INK_HOVER: f32 = 0.10;
pub const INK_SELECTED: f32 = 0.13;
pub const INK_PRESSED: f32 = 0.20;

/// The colour a sleeve lends to the page: its background. One that is nearly
/// grey would make any app's grey, so it takes a little of its accent.
pub fn page_seed(background: Rgba, accent: Rgba) -> Rgba {
    let (bg, ac) = (to_oklch(background), to_oklch(accent));
    let grey = 1.0 - (bg.chroma / GREY).min(1.0);
    if grey == 0.0 || ac.chroma < GREY {
        return background;
    }
    let mut out = to_oklch(accent.with_alpha(0.3 * grey).over(background));
    out.l = bg.l;
    from_oklch(out, 1.0)
}

/// The colour it lends to the deck: its accent, or its background where that has
/// more to say.
pub fn deck_seed(background: Rgba, accent: Rgba) -> Rgba {
    if to_oklch(accent).chroma >= GREY { accent } else { background }
}

impl Range {
    fn of(&self, sleeve: Rgba) -> Rgba {
        let mut c = to_oklch(sleeve);
        c.l = self.light.0 + self.light.1 * c.l;
        c.chroma = self.chroma * (1.0 - (-c.chroma / PALE).exp());
        shown(c)
    }
}

/// Lightness, chroma, and hue in degrees (OKLCH).
pub fn to_lch(c: Rgba) -> [f32; 3] {
    let c = to_oklch(c);
    [c.l, c.chroma, c.hue.into_degrees()]
}

/// The colour of a lightness, chroma and hue, with less chroma where a screen
/// has no more of it.
pub fn from_lch([l, chroma, hue]: [f32; 3]) -> Rgba {
    shown(Oklch::new(l, chroma, hue))
}

/// `c` with as much of its chroma as a screen has at that lightness. Cutting the
/// channels off instead would change how light it is.
fn shown(mut c: Oklch) -> Rgba {
    let fits = |c: Oklch| {
        let s = LinSrgb::from_color_unclamped(c);
        [s.red, s.green, s.blue].iter().all(|v: &f32| (-1e-4..=1.0001).contains(v))
    };
    if !fits(c) {
        let (mut lo, mut hi) = (0.0, c.chroma);
        for _ in 0..12 {
            c.chroma = (lo + hi) / 2.0;
            if fits(c) { lo = c.chroma } else { hi = c.chroma }
        }
        c.chroma = lo;
    }
    from_oklch(c, 1.0)
}

impl Theme {
    /// Solid surfaces and the shapes that go with them: square corners, no
    /// mirror under the covers, and names that are a little stronger, since
    /// nothing but them and the covers says what is what.
    pub fn make_flat(&mut self) {
        if std::mem::replace(&mut self.flat, true) {
            return;
        }
        // One ink for every ground there can be. It is the theme's own as far as
        // that can be read.
        let grounds: Vec<Rgba> = extremes().flat_map(|c| [self.page(c), self.deck(c)]).collect();
        let pole = self.pole();
        let ink = self.tokens.text_primary.over(self.tokens.surface_base);
        let reads = |c: &Rgba| {
            grounds.iter().all(|g| contrast(*c, *g) >= 6.0 && contrast(*c, c.with_alpha(INK_PRESSED).over(*g)) >= 4.5)
        };
        self.tokens.text_primary =
            (0..=50).map(|i| pole.with_alpha(i as f32 / 50.0).over(ink)).find(reads).unwrap_or(pole);
        self.tokens = self.tokens_on(self.page(self.tokens.surface_base));

        (self.radii.cover, self.radii.row, self.radii.button) = (2.0, 2.0, 2.0);
        let g = &mut self.glass;
        for recipe in [&mut g.header, &mut g.caption, &mut g.player, &mut g.results, &mut g.sheet] {
            (recipe.radius_compact, recipe.radius_wide) = (4.0, 4.0);
        }
        self.coverflow.reflection = 0.0;
        self.coverflow_compact.reflection = 0.0;
        for set in [&mut self.type_scale.compact, &mut self.type_scale.wide] {
            set.album_title.weight = 750;
            set.artist_entry.weight = 750;
            set.listening_song.weight = 750;
            set.player_title.weight = 680;
        }
    }

    /// Whether the ink is light: the theme is a dark one.
    pub(crate) fn dark(&self) -> bool {
        let base = self.tokens.surface_base;
        contrast(PAPER, base) > contrast(BLACK, base)
    }

    fn pole(&self) -> Rgba {
        if self.dark() { PAPER } else { BLACK }
    }

    /// The page that a sleeve of this colour gives; see [`page_seed`].
    pub fn page(&self, sleeve: Rgba) -> Rgba {
        PAGE[usize::from(!self.dark())].of(sleeve)
    }

    /// The deck that it gives; see [`deck_seed`].
    pub fn deck(&self, sleeve: Rgba) -> Rgba {
        DECK[usize::from(!self.dark())].of(sleeve)
    }

    /// A sheet that lies on `ground`.
    pub fn sheet_on(&self, ground: Rgba) -> Rgba {
        let mut c = to_oklch(ground);
        // Paper cannot get much lighter than paper.
        c.l = if self.dark() { c.l + SHEET } else { (c.l + SHEET).min(0.985) };
        shown(c)
    }

    /// The colours of what lies on `ground`, in a flat theme.
    pub fn tokens_on(&self, ground: Rgba) -> Tokens {
        let mut t = self.tokens;
        let ink = |amount: f32| t.text_primary.with_alpha(amount);
        // The most that lies under quiet words: a selected row under the pointer.
        let under = ink(INK_HOVER).over(ink(INK_SELECTED).over(ground));
        let quiet = |amount: f32| {
            let more = (0..12).map(|i| ink((amount + 0.02 * i as f32).min(1.0)));
            more.map(|c| c.over(ground)).find(|c| contrast(*c, under) >= 4.6).unwrap_or(t.text_primary)
        };
        (t.text_secondary, t.text_faint) = (quiet(0.76), quiet(0.70));
        (t.surface_base, t.room_substrate, t.window_fallback) = (ground, ground, ground);
        (t.surface_raised, t.surface_overlay) = (ground, self.sheet_on(ground));
        (t.coverflow_floor, t.glass_tint, t.glass_rim) = (ground, ground, ink(0.2));
        (t.hover, t.pressed, t.selected) = (ink(INK_HOVER), ink(INK_PRESSED), ink(INK_SELECTED));
        (t.accent, t.playing, t.playback_fill, t.focus_ring) =
            (t.text_primary, t.text_primary, t.text_primary, t.text_primary);
        t.playback_track = ink(0.26);
        t
    }
}

/// Sleeves at the ends of what a surface can be made from.
fn extremes() -> impl Iterator<Item = Rgba> {
    (0..16).map(|i| {
        let on = |bit: u8| if i & bit == 0 { 0.0 } else if i < 8 { 1.0 } else { 0.5 };
        Rgba::new(on(1), on(2), on(4), 1.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin_glass;

    /// The built-in theme, and one on paper.
    fn themes() -> [Theme; 2] {
        let mut paper = builtin_glass();
        paper.tokens = crate::generate(
            Rgba::rgb8(0xF6, 0xF2, 0xEA, 1.0),
            Rgba::rgb8(0x22, 0x1E, 0x1A, 1.0),
            Rgba::rgb8(0xB0, 0x3A, 0x2E, 1.0),
        );
        [builtin_glass(), paper].map(|mut t| {
            t.make_flat();
            t
        })
    }

    #[test]
    fn every_word_reads_on_the_colours_of_every_sleeve() {
        for theme in themes() {
            for sleeve in extremes() {
                let (page, deck) = (theme.page(sleeve), theme.deck(sleeve));
                for ground in [page, deck, theme.sheet_on(page)] {
                    let t = theme.tokens_on(ground);
                    for under in [ground, t.hover.over(ground), t.hover.over(t.selected.over(ground))] {
                        for ink in [t.text_primary, t.text_secondary, t.text_faint] {
                            assert!(contrast(ink, under) >= 4.5, "{}: {} on {}", sleeve.to_hex(), ink.to_hex(), under.to_hex());
                        }
                    }
                    assert!(contrast(t.text_primary, t.pressed.over(ground)) >= 4.5);
                    // How much of a song is over, and the ring of the keyboard.
                    assert!(contrast(t.playback_fill, t.playback_track.over(ground)) >= 3.0);
                    assert!(contrast(t.focus_ring, ground) >= 3.0);
                }
            }
        }
    }

    #[test]
    fn what_is_heard_stands_out_from_any_page() {
        for theme in themes() {
            for a in extremes() {
                for b in extremes() {
                    let (page, deck) = (theme.page(a), theme.deck(b));
                    assert!(contrast(page, deck) >= 1.3, "{} beside {}", page.to_hex(), deck.to_hex());
                    // The row of the song that plays has the quiet ink of its page.
                    assert!(contrast(theme.tokens_on(page).text_primary, deck) >= 4.5);
                }
            }
        }
    }

    #[test]
    fn a_grey_sleeve_takes_a_little_of_its_accent() {
        let (grey, red) = (Rgba::rgb8(0x40, 0x40, 0x40, 1.0), Rgba::rgb8(0xD0, 0x30, 0x20, 1.0));
        assert!(to_oklch(page_seed(grey, red)).chroma > 0.02);
        assert_eq!(page_seed(red, grey), red);
        assert_eq!(page_seed(grey, grey), grey);
        assert_eq!((deck_seed(grey, red), deck_seed(red, grey)), (red, red));
    }

    #[test]
    fn making_it_flat_twice_changes_nothing_more() {
        let [once, _] = themes();
        let mut twice = once.clone();
        twice.make_flat();
        assert_eq!(once, twice);
        assert!(once.flat && !builtin_glass().flat);
    }
}

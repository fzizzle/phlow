//! Glass is a dark room with light ink in it, whatever the theme. A light theme lends it
//! its accent, and has its paper and its dark ink in the flat finish.

use palette::Oklch;

use crate::generate::{mix, to_oklch};
use crate::{Rgba, Theme, builtin_glass, contrast, from_lch};

/// The room where its light is brightest behind something that is written there.
const LIT: Rgba = Rgba::new(0.145, 0.145, 0.145, 1.0);
/// What a mark in the accent has on every ground of the room, and the name of the song that plays.
const MARK_CONTRAST: f32 = 3.0;
const TEXT_CONTRAST: f32 = 4.5;

impl Theme {
    /// The colours of a light theme for the glass finish. A dark theme stays as it is.
    pub fn make_glass(&mut self) {
        if self.dark() {
            return;
        }
        let mut t = builtin_glass().tokens;
        let grounds = [t.surface_base, t.room_substrate, LIT].map(|g| [g, t.selected.over(g)]);
        let lifted = |least| lifted(self.tokens.accent, grounds.as_flattened(), least);
        let accent = lifted(MARK_CONTRAST);
        (t.accent, t.playback_fill, t.playing) = (accent, accent, lifted(TEXT_CONTRAST));
        t.focus_ring = mix(accent, Rgba::white(1.0), 0.5);
        self.tokens = t;
    }
}

/// `c`, as much lighter as it has to be for a contrast of `least` on all `grounds`, in its own hue.
fn lifted(c: Rgba, grounds: &[Rgba], least: f32) -> Rgba {
    let Oklch { l, chroma, hue } = to_oklch(c);
    let steps = (0..=50).map(|i| l + (1.0 - l) * i as f32 / 50.0);
    let mut tried = steps.map(|l| from_lch([l, chroma, hue.into_degrees()]));
    tried.find(|c| grounds.iter().all(|g| contrast(*c, *g) >= least)).unwrap_or(Rgba::white(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paper(accent: Rgba) -> Theme {
        let mut theme = builtin_glass();
        theme.tokens = crate::generate(Rgba::rgb8(0xF2, 0xEE, 0xE6, 1.0), Rgba::rgb8(0x1C, 0x1B, 0x19, 1.0), accent);
        theme
    }

    #[test]
    fn a_light_theme_lends_the_dark_room_its_accent_and_nothing_else() {
        let glass = builtin_glass().tokens;
        for (r, g, b) in [(0xA8, 0x43, 0x1F), (0x10, 0x10, 0x60), (0x00, 0x30, 0x10), (0xFF, 0xD0, 0x40), (0, 0, 0)] {
            let accent = Rgba::rgb8(r, g, b, 1.0);
            let mut theme = paper(accent);
            theme.make_glass();
            let t = theme.tokens;
            assert_eq!((t.surface_base, t.text_primary, t.text_secondary, t.text_faint), (glass.surface_base, glass.text_primary, glass.text_secondary, glass.text_faint));
            for ground in [t.surface_base, t.room_substrate, LIT] {
                for mark in [t.accent, t.focus_ring, t.playback_fill] {
                    assert!(contrast(mark, t.selected.over(ground)) >= 3.0, "{} of {}", mark.to_hex(), accent.to_hex());
                }
                assert!(contrast(t.playing, t.selected.over(ground)) >= 4.5, "{} of {}", t.playing.to_hex(), accent.to_hex());
            }
            let ([_, chroma, was], [_, _, is]) = (crate::to_lch(accent), crate::to_lch(t.accent));
            let off = (is - was).rem_euclid(360.0);
            assert!(chroma < 0.02 || off.min(360.0 - off) < 4.0, "{} became {}", accent.to_hex(), t.accent.to_hex());
        }
        let bright = Rgba::rgb8(0xFF, 0xD0, 0x40, 1.0);
        let mut theme = paper(bright);
        theme.make_glass();
        assert!(contrast(theme.tokens.accent, bright) < 1.02, "one that can be seen stays");
    }

    #[test]
    fn a_dark_theme_is_glass_already() {
        let mut theme = builtin_glass();
        theme.make_glass();
        assert_eq!(theme, builtin_glass());
    }
}

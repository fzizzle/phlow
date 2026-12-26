//! Flat: the other finish, of solid colours. Nothing is seen through anything,
//! so nothing is blurred, baked or shaded for it.
//!
//! Three grounds make up the window. The page has the colour of the record that
//! is looked at, a sheet is one step up from its page, and the deck has the
//! colour of the record that is heard. Whatever else has the deck's colour is
//! what plays. One ink lies on all of them.
//!
//! What paints asks [`ink`] for the colour of its marks. That is white on glass,
//! and the ink of the frame that is being drawn in flat.

use std::cell::Cell;
use std::time::{Duration, Instant};

use gpui::{BoxShadow, Hsla, point, px};
use phlow_theme::{Rgba, Theme, Tokens};

/// What the surfaces are made of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Finish {
    #[default]
    Glass,
    Flat,
}

impl Finish {
    pub const ALL: [Self; 2] = [Self::Glass, Self::Flat];

    /// Its name in the state file and on the command line. These never change.
    pub fn key(self) -> &'static str {
        match self {
            Self::Glass => "glass",
            Self::Flat => "flat",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.key() == key)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Glass => "Glass",
            Self::Flat => "Flat",
        }
    }

    pub fn other(self) -> Self {
        if self == Self::Glass { Self::Flat } else { Self::Glass }
    }
}

// ---------------------------------------------------------------- the grounds

/// How long a ground takes for most of the way to another colour.
const PACE: Duration = Duration::from_millis(90);
/// Nearer than this is there.
const THERE: f32 = 0.5 / 255.0;

/// A colour that follows another one. It starts where it is first sent, and may
/// be sent elsewhere at any time.
#[derive(Clone, Copy, Debug, Default)]
struct Follow(Option<Rgba>);

impl Follow {
    /// `left` is how much of the way is left after this frame. Returns the colour,
    /// and whether it goes on.
    fn go(&mut self, to: Rgba, left: f32) -> (Rgba, bool) {
        let at = self.0.map_or(to, |at| at.with_alpha(left).over(to));
        let far = [at.r - to.r, at.g - to.g, at.b - to.b].iter().any(|d| d.abs() > THERE);
        let at = if far { at } else { to };
        self.0 = Some(at);
        (at, far)
    }
}

/// The two grounds that follow the music.
#[derive(Clone, Copy, Debug, Default)]
pub struct Grounds {
    page: Follow,
    deck: Follow,
    last: Option<Instant>,
}

impl Grounds {
    /// The grounds of this frame, on their way to `page` and `deck`, or there at
    /// once if they are to be `still`. Returns whether another frame is needed.
    pub fn go(&mut self, page: Rgba, deck: Rgba, still: bool, now: Instant) -> (Rgba, Rgba, bool) {
        // After a rest the first step is that of a single frame.
        let dt = self.last.replace(now).map_or(Duration::ZERO, |then| now.saturating_duration_since(then));
        let dt = dt.min(Duration::from_millis(34)).as_secs_f32();
        let left = if still { 0.0 } else { (-dt / PACE.as_secs_f32()).exp() };
        let ((page, a), (deck, b)) = (self.page.go(page, left), self.deck.go(deck, left));
        (page, deck, a || b)
    }
}

/// The colours for what lies on each ground in one frame. On glass they are the
/// same three times.
#[derive(Clone, Copy, Debug)]
pub struct Surfaces {
    pub page: Tokens,
    pub sheet: Tokens,
    pub deck: Tokens,
}

impl Surfaces {
    pub fn glass(tokens: Tokens) -> Self {
        Self { page: tokens, sheet: tokens, deck: tokens }
    }

    pub fn flat(theme: &Theme, page: Rgba, deck: Rgba) -> Self {
        let [page, sheet, deck] = [page, theme.sheet_on(page), deck].map(|c| theme.tokens_on(c));
        Self { page, sheet, deck }
    }
}

// ---------------------------------------------------------------- the ink

/// What the painters of a flat frame need.
#[derive(Clone, Copy)]
struct Colours {
    ink: Hsla,
    page: Hsla,
    deck: Hsla,
}

thread_local! {
    /// The colours of the frame that this thread draws, or none on glass. A frame
    /// is built and painted in one go.
    static COLOURS: Cell<Option<Colours>> = const { Cell::new(None) };
}

fn hsla(c: Rgba) -> Hsla {
    gpui::Rgba { r: c.r, g: c.g, b: c.b, a: c.a }.into()
}

/// From here on this thread draws a frame on these surfaces, or one of glass.
pub(crate) fn begin(on: Option<&Surfaces>) {
    COLOURS.set(on.map(|s| Colours {
        ink: hsla(s.page.text_primary),
        page: hsla(s.page.surface_base),
        deck: hsla(s.deck.surface_base),
    }));
}

/// Whether this frame is flat.
pub(crate) fn on() -> bool {
    COLOURS.get().is_some()
}

/// `a` of what marks are made with.
pub(crate) fn ink(a: f32) -> Hsla {
    COLOURS.get().map_or(gpui::hsla(0.0, 0.0, 1.0, a), |c| c.ink.opacity(a))
}

/// The page, which keeps apart what lies on it: a gap instead of a shadow.
pub(crate) fn gap() -> Option<Hsla> {
    COLOURS.get().map(|c| c.page)
}

/// What lies under the song that plays, wherever it is listed.
pub(crate) fn playing() -> Option<Hsla> {
    COLOURS.get().map(|c| c.deck)
}

/// White, for what is drawn on a cover: the ink is for what lies on a surface.
pub(crate) fn light(a: f32) -> Hsla {
    gpui::hsla(0.0, 0.0, 1.0, a)
}

/// The light along the edge of a cover. In flat a cover ends where it ends.
pub(crate) fn rim(a: f32) -> Hsla {
    light(if on() { 0.0 } else { a })
}

/// The shadows that lift something in glass. In flat nothing is lifted.
pub(crate) fn lifted(shadows: Vec<BoxShadow>) -> Vec<BoxShadow> {
    if on() { Vec::new() } else { shadows }
}

/// A corner of `r` in glass. In flat what is not round is cut square.
pub(crate) fn corner(r: f32) -> f32 {
    if on() { r.min(2.0) } else { r }
}

/// What a sheet puts over the window behind it: `a` of the dark in glass, and in
/// flat rather more of the page, which the rest sinks into.
pub(crate) fn veil(a: f32) -> Hsla {
    gap().unwrap_or(gpui::rgba(0x05080DFF).into()).opacity(if on() { (a + 0.3).min(1.0) } else { a })
}

/// The page where it is light. A record that is not in front sinks into it there,
/// as it does into the dark everywhere else.
pub(crate) fn paper() -> Option<Hsla> {
    gap().filter(|page| page.l > 0.5)
}

/// What keeps something apart from what it lies on: its `shadows` in glass, and
/// in flat a line `wide` in the colour of the page, as if it had been cut out.
pub(crate) fn apart(wide: f32, shadows: Vec<BoxShadow>) -> Vec<BoxShadow> {
    gap().map_or(shadows, |color| {
        let none = px(0.0);
        vec![BoxShadow { color, offset: point(none, none), blur_radius: none, spread_radius: px(wide), inset: false }]
    })
}

/// Something small over everything else: its ground, and what is written on it.
/// In flat they are the other way round, so that it needs no edge.
pub(crate) fn bubble() -> (Hsla, Hsla) {
    let glass = gpui::Rgba { r: 0x18 as f32 / 255.0, g: 0x21 as f32 / 255.0, b: 0x28 as f32 / 255.0, a: 1.0 };
    gap().map_or((glass.into(), light(1.0)), |page| (ink(1.0), page))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgba = Rgba::new(0.5, 0.1, 0.1, 1.0);
    const BLUE: Rgba = Rgba::new(0.1, 0.1, 0.5, 1.0);

    #[test]
    fn a_ground_starts_in_its_place_and_goes_to_the_next() {
        let (mut g, t0) = (Grounds::default(), Instant::now());
        assert_eq!(g.go(RED, BLUE, false, t0), (RED, BLUE, false), "it does not come from anywhere");
        let mut frames = 0;
        loop {
            frames += 1;
            let (page, deck, goes_on) = g.go(BLUE, BLUE, false, t0 + Duration::from_millis(16 * frames));
            assert_eq!(deck, BLUE);
            if !goes_on {
                assert_eq!(page, BLUE);
                break;
            }
            assert!(page.b > RED.b && page.b < BLUE.b, "{page:?}");
        }
        assert!((15..60).contains(&frames), "{frames} frames");
    }

    #[test]
    fn with_little_motion_it_is_there_at_once() {
        let (mut g, now) = (Grounds::default(), Instant::now());
        g.go(RED, RED, true, now);
        assert_eq!(g.go(BLUE, BLUE, true, now), (BLUE, BLUE, false));
    }

    #[test]
    fn marks_are_white_on_glass_and_ink_in_flat() {
        begin(None);
        assert_eq!((ink(0.5), gap(), playing(), on()), (gpui::hsla(0.0, 0.0, 1.0, 0.5), None, None, false));
        let mut theme = phlow_theme::builtin_glass();
        theme.make_flat();
        let s = Surfaces::flat(&theme, theme.page(RED), theme.deck(BLUE));
        begin(Some(&s));
        assert_eq!(ink(1.0), hsla(s.page.text_primary));
        assert_eq!((gap(), playing()), (Some(hsla(s.page.surface_base)), Some(hsla(s.deck.surface_base))));
        begin(None);
        assert!(!on());
    }
}

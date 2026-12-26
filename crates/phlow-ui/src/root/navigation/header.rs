//! The header while one's place is kept. In a wide window the three views stand
//! together, each with its name, which never changes, and under it what it will
//! show. Compact windows keep their icons.

use std::rc::Rc;

use gpui::{AnyElement, FocusHandle, IntoElement, ParentElement, SharedString, Styled, Window, div, point, px};
use phlow_theme::Tokens;

use super::Heading;
use crate::caption::sanitize_caption_line;
use crate::glass::{ICON_SIZE, hsla};
use crate::header::{Control, HeaderLayout, Rect, header_layout};
use crate::icons::icon;
use crate::layout::{Frame, SizeClass};
use crate::root::inlay::layer_with_app;
use crate::root::{PhlowRoot, white};
use crate::search::field_rect;
use crate::text::{BODY_TRACKING, Line, Look, fit_line, full_line};

/// The three views, in the order of their keys.
const VIEWS: [Control; 3] = [Control::Albums, Control::Artists, Control::Songs];
const PAD: f32 = 3.0;
const GAP: f32 = 2.0;
/// From the glass to the open field of search.
const CLEAR: f32 = 8.0;
/// The widest a view gets, and from what width on there is room for a second line.
const WIDEST: f32 = 188.0;
const TWO_LINES: f32 = 132.0;
/// From the edge to the icon, from there to the words, and what is left after them.
const INSET: (f32, f32, f32) = (10.0, 8.0, 8.0);
/// Height of the name and of the line under it.
const LINES: (f32, f32) = (17.0, 15.0);

/// The words on one view.
pub(super) struct Words {
    name: Line,
    under: Option<Line>,
}

/// What the words were set for: library, theme, scale, width.
type Set = (u64, u64, f32, f32);

#[derive(Default)]
pub(in crate::root) struct Labels {
    set: Option<(Set, Option<Heading>)>,
    /// All that stands under each name.
    whole: [SharedString; 3],
    words: Option<[Rc<Words>; 3]>,
}

/// The header with its three views side by side, if they fit beside the open
/// search. A view is as wide with Back as without, and the rest stays where it is.
pub(in crate::root) fn labelled(f: &Frame, back: bool) -> Option<HeaderLayout> {
    if f.class != SizeClass::Wide {
        return None;
    }
    let mut hl = header_layout(f, back);
    let side = f.header_button();
    let room = field_rect(f, true).x - CLEAR - hl.left.x - 2.0 * PAD - (side + GAP) - 2.0 * GAP;
    let w = (room / 3.0).floor().min(WIDEST);
    let y = hl.left.y + PAD;
    let mut x = hl.left.x + PAD + if back { side + GAP } else { 0.0 };
    for view in VIEWS {
        let (_, rect) = hl.controls.iter_mut().find(|(c, _)| *c == view)?;
        *rect = Rect { x, y, w, h: side };
        x += w + GAP;
    }
    hl.left.w = x - GAP + PAD - hl.left.x;
    Some(hl)
}

impl PhlowRoot {
    /// The header as it stands in `f` now.
    pub(in crate::root) fn header_plan(&self, f: &Frame, back: bool) -> HeaderLayout {
        if self.one_key() {
            return crate::root::controls::centred(f, back);
        }
        self.keeps_place().then(|| labelled(f, back)).flatten().unwrap_or_else(|| header_layout(f, back))
    }

    /// Whether the views have their names on them.
    pub(in crate::root) fn header_labelled(&self, f: &Frame) -> bool {
        self.keeps_place() && f.class == SizeClass::Wide
    }

    /// Sets the words for this frame. While covers pass they stay what they were.
    pub(in crate::root) fn label_header(&mut self, hl: &HeaderLayout, f: &Frame, scale: f32, window: &Window) {
        if !self.header_labelled(f) {
            self.navigation.header = Labels::default();
            return;
        }
        let Some(width) = hl.controls.iter().find(|(c, _)| *c == Control::Albums).map(|(_, r)| r.w) else { return };
        let set = (self.snap.generation, self.theme_rev, scale, width);
        let old = self.navigation.header.set;
        if old.is_some_and(|(before, _)| before == set) && self.stack.travelling() {
            return;
        }
        let heading = self.heading();
        if old == Some((set, heading)) {
            return;
        }
        let s = &self.snap;
        let says = |c: Control| -> SharedString {
            let Some(h) = heading else { return SharedString::default() };
            let text: &str = match c {
                Control::Artists => &s.artists[h.artist as usize].name,
                Control::Songs => h.song.map_or("", |t| &s.tracks[t as usize].title),
                _ => &s.albums[h.album as usize].title,
            };
            sanitize_caption_line(text).into_owned().into()
        };
        let look = |weight: f32, size: f32, line: f32| Look {
            family: self.theme.fonts.body.clone().into(),
            weight,
            size,
            line,
            tracking: BODY_TRACKING,
        };
        let row = &self.theme.type_scale.set(false).row;
        let (name, under) = (look(row.weight as f32, 13.0, LINES.0), look(row.weight as f32, 11.5, LINES.1));
        let room = width - INSET.0 - ICON_SIZE - INSET.1 - INSET.2;
        let whole = VIEWS.map(says);
        let words = std::array::from_fn(|i| {
            let under = (width >= TWO_LINES && !whole[i].is_empty()).then(|| fit_line(&whole[i], &under, room, window));
            Rc::new(Words { name: full_line(VIEWS[i].tip(), &name, window), under })
        });
        self.navigation.header = Labels { set: Some((set, heading)), whole, words: Some(words) };
    }

    /// The icon and the words of a view that has some.
    pub(in crate::root) fn header_words(&self, c: Control, rect: Rect, ink: f32, tokens: &Tokens) -> Option<AnyElement> {
        let at = VIEWS.iter().position(|v| *v == c)?;
        let words = self.navigation.header.words.as_ref()?[at].clone();
        let quiet = if self.pressed(c) { white(0.86) } else { hsla(tokens.text_secondary) };
        let sign = div().absolute().left(px(INSET.0)).top(px((rect.h - ICON_SIZE) / 2.0)).child(icon(c.glyph(), ICON_SIZE, white(ink)));
        let lines = layer_with_app(move |b, window, cx| {
            let high = words.name.height() + words.under.as_ref().map_or(0.0, Line::height);
            let (x, top) = (b.left() + px(INSET.0 + ICON_SIZE + INSET.1), b.top() + (b.size.height - px(high)) / 2.0);
            let origin = window.pixel_snap_point(point(x, top));
            words.name.paint(origin, white(ink), window, cx);
            if let Some(under) = &words.under {
                let origin = window.pixel_snap_point(point(x, top + px(words.name.height())));
                under.paint(origin, quiet, window, cx);
            }
        });
        Some(div().absolute().size_full().child(sign).child(lines).into_any_element())
    }

    /// The place of a control for Tab, which goes along them as they stand.
    pub(in crate::root) fn header_stop(&self, c: Control, handle: FocusHandle) -> FocusHandle {
        if self.one_key() { handle.tab_index(crate::root::controls::order(c)) } else { handle }
    }

    /// The name of a view and all of what it will show.
    pub(in crate::root) fn header_tip(&self, c: Control) -> Option<SharedString> {
        let labels = &self.navigation.header;
        let whole = &labels.whole[VIEWS.iter().position(|v| *v == c)?];
        (labels.words.is_some() && !whole.is_empty()).then(|| format!("{} · {whole}", c.tip()).into())
    }
}

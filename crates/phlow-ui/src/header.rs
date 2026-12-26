//! The header: a left group (Back when scoped, Albums, Artists, Songs) and a
//! right cluster of a standalone magnifier and a pair of tools, the shortcuts and
//! the settings, with the draft's geometry (`header`, `.group`, `#search`,
//! `.cluster`). No logo, no counts.

use crate::icons::Glyph;
use crate::layout::{Frame, SizeClass};

/// A rectangle in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

/// The key that opens the settings, as every program of the system has it.
pub const SETTINGS_KEY: &str = if cfg!(target_os = "macos") { "Cmd ," } else { "Ctrl ," };

/// Header controls, in tab order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Control {
    Back,
    Albums,
    Artists,
    Songs,
    Search,
    Keyboard,
    Settings,
}

impl Control {
    pub const ALL: &'static [Control] = &[
        Control::Back,
        Control::Albums,
        Control::Artists,
        Control::Songs,
        Control::Search,
        Control::Keyboard,
        Control::Settings,
    ];

    /// Stable element and accessibility identifier.
    pub fn id(self) -> &'static str {
        match self {
            Control::Back => "header-back",
            Control::Albums => "header-albums",
            Control::Artists => "header-artists",
            Control::Search => "header-search",
            Control::Songs => "header-songs",
            Control::Keyboard => "header-keyboard",
            Control::Settings => "header-settings",
        }
    }

    /// Hint text and accessible label.
    pub fn tip(self) -> &'static str {
        match self {
            Control::Back => "Back",
            Control::Albums => "Albums",
            Control::Artists => "Artists",
            Control::Search => "Search",
            Control::Songs => "Songs",
            Control::Keyboard => "Keyboard shortcuts",
            Control::Settings => "Settings",
        }
    }

    /// The key shown in the hint chip.
    pub fn key(self) -> &'static str {
        match self {
            Control::Back => "Esc",
            Control::Albums => "1",
            Control::Artists => "2",
            Control::Search => "/",
            Control::Songs => "3",
            Control::Keyboard => "?",
            Control::Settings => SETTINGS_KEY,
        }
    }

    /// The shortcut announced to assistive technology (`aria-keyshortcuts`).
    pub fn aria_keys(self) -> &'static str {
        match self {
            Control::Back => "Escape",
            Control::Keyboard => "Shift+?",
            Control::Settings if cfg!(target_os = "macos") => "Meta+,",
            Control::Settings => "Control+,",
            other => other.key(),
        }
    }

    pub fn glyph(self) -> Glyph {
        match self {
            Control::Back => Glyph::Back,
            Control::Albums => Glyph::Albums,
            Control::Artists => Glyph::Artists,
            Control::Search => Glyph::Search,
            Control::Songs => Glyph::Songs,
            Control::Keyboard => Glyph::Keyboard,
            Control::Settings => Glyph::Gear,
        }
    }

    /// Tab order position (1-based, as GPUI tab indices).
    pub fn tab_index(self) -> isize {
        Control::ALL.iter().position(|c| *c == self).unwrap_or(0) as isize + 1
    }
}

/// Positions of the header's glass faces and buttons.
#[derive(Clone, Debug, PartialEq)]
pub struct HeaderLayout {
    /// Left group glass.
    pub left: Rect,
    /// Standalone search glass.
    pub search: Rect,
    /// Keyboard/Settings group glass.
    pub tools: Rect,
    /// Every visible control in tab order.
    pub controls: Vec<(Control, Rect)>,
}

const PAD: f32 = 3.0;
const GAP: f32 = 2.0;
/// Below this width the groups stand closer, so that Back has room beside them.
const TIGHT: f32 = 350.0;

/// Lays out the header for `f`. `back` adds Back in front of the left group.
pub fn header_layout(f: &Frame, back: bool) -> HeaderLayout {
    let (inset, button, gap, cluster_gap) = match f.class {
        SizeClass::Compact if f.w < TIGHT => (8.0, 40.0, 0.0, 3.0),
        SizeClass::Compact => (16.0, 40.0, GAP, 6.0),
        SizeClass::Wide => (32.0, 42.0, GAP, 8.0),
    };
    let top = f.header_top();
    let face = button + 2.0 * PAD;
    let group_w = |n: usize| 2.0 * PAD + n as f32 * button + (n.saturating_sub(1)) as f32 * gap;
    let mut controls = Vec::with_capacity(7);

    let views = [Control::Back, Control::Albums, Control::Artists, Control::Songs];
    let left_set = &views[usize::from(!back)..];
    let left = Rect { x: inset, y: top, w: group_w(left_set.len()), h: face };
    for (i, c) in left_set.iter().enumerate() {
        let x = left.x + PAD + i as f32 * (button + gap);
        controls.push((*c, Rect { x, y: top + PAD, w: button, h: button }));
    }

    let tools = Rect { x: f.w - inset - group_w(2), y: top, w: group_w(2), h: face };
    let search = Rect { x: tools.x - cluster_gap - face, y: top, w: face, h: face };
    controls.push((Control::Search, Rect { x: search.x + PAD, y: top + PAD, w: button, h: button }));
    for (i, c) in [Control::Keyboard, Control::Settings].iter().enumerate() {
        let x = tools.x + PAD + i as f32 * (button + gap);
        controls.push((*c, Rect { x, y: top + PAD, w: button, h: button }));
    }
    HeaderLayout { left, search, tools, controls }
}

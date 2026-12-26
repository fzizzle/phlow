//! Which new behaviours are being tried, without a window. Each can be chosen by
//! itself, and one switch goes back and forth between the player as it is and
//! the player with the chosen ones. The switch never changes the choice.

use crate::header::Rect;
use crate::layout::Frame;
use crate::style_picture::tiles_height;

/// One composition at a time, independently of the rest of the experiments.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ListeningStyle {
    #[default]
    Sleeve,
    Overtones,
    LineByLine,
    StillWater,
    PaintedWall,
}

impl ListeningStyle {
    pub const ALL: [Self; 5] = [Self::Sleeve, Self::Overtones, Self::LineByLine, Self::StillWater, Self::PaintedWall];

    pub fn key(self) -> &'static str {
        match self {
            Self::Sleeve => "sleeve",
            Self::Overtones => "overtones",
            Self::LineByLine => "line-by-line",
            Self::StillWater => "still-water",
            Self::PaintedWall => "painted-wall",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        // For a while it was tried in two ways, and this one was chosen.
        let key = if key == "line-by-line-ridges" { "line-by-line" } else { key };
        Self::ALL.into_iter().find(|style| style.key() == key)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Sleeve => "Sleeve",
            Self::Overtones => "Overtones",
            Self::LineByLine => "Line by Line",
            Self::StillWater => "Still Water",
            Self::PaintedWall => "Painted Wall",
        }
    }

    /// The next of them, and after the last the first again.
    pub fn next(self) -> Self {
        self.beside(true)
    }

    /// The one after it, or before it.
    pub fn beside(self, forth: bool) -> Self {
        let step = if forth { 1 } else { Self::ALL.len() - 1 };
        Self::ALL[(self as usize + step) % Self::ALL.len()]
    }

    /// Whether it draws from the measured rows of a song.
    pub fn needs_rows(self) -> bool {
        match self {
            Self::Sleeve | Self::Overtones | Self::LineByLine => false,
            Self::StillWater | Self::PaintedWall => true,
        }
    }
}

/// A behaviour the listener can compare with the original player.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Experiment {
    Playbar,
    Controls,
    Pulse,
    Albums,
    Navigation,
    Search,
    Queue,
    Listening,
    Artists,
    Songs,
    Help,
    Import,
}

impl Experiment {
    /// In the order of the panel.
    pub const ALL: [Self; 12] = [
        Self::Playbar,
        Self::Controls,
        Self::Pulse,
        Self::Albums,
        Self::Navigation,
        Self::Search,
        Self::Queue,
        Self::Listening,
        Self::Artists,
        Self::Songs,
        Self::Help,
        Self::Import,
    ];

    /// Its name in the state file and on the command line. These never change.
    pub fn key(self) -> &'static str {
        match self {
            Self::Playbar => "playbar",
            Self::Controls => "controls",
            Self::Pulse => "pulse",
            Self::Albums => "albums",
            Self::Navigation => "navigation",
            Self::Search => "search",
            Self::Queue => "queue",
            Self::Listening => "listening",
            Self::Artists => "artists",
            Self::Songs => "songs",
            Self::Help => "help",
            Self::Import => "import",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.key() == key)
    }

    /// What the panel calls it, and what it says about it.
    pub fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Playbar => ("Drawn playbar", "The song as lines, pulled up to seek finer"),
            Self::Controls => ("One Key", "Centred views and a moving play key"),
            Self::Pulse => ("Ribbon pulse", "A light touch on Drawn at play and pause"),
            Self::Albums => ("Refile albums", "Click a detail to sort around this album"),
            Self::Navigation => ("Keep my place", "Press . to visit Now Playing and return"),
            Self::Search => ("Forgiving search", "Find music by initials or a misspelled title"),
            Self::Queue => ("Queue tools", "See when it ends, play one song next, undo"),
            Self::Listening => ("Immersive Listening", "F to listen · V to change the artwork"),
            Self::Artists => ("Records under artists", "Opens an artist’s records in the list"),
            Self::Songs => ("Wall of covers", "Pick songs by cover art above the table"),
            Self::Help => ("Key hints", "Hold Alt for hints, F1 for the keyboard"),
            Self::Import => ("Import feedback", "What a scan is doing and what is missing"),
        }
    }

    fn bit(self) -> u16 {
        1 << self as u16
    }
}

/// The experiments that were chosen, and whether they are on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Experiments {
    /// The switch: off is the player as it is, whatever is chosen.
    pub on: bool,
    chosen: u16,
    pub listening_style: ListeningStyle,
}

impl Experiments {
    /// Initial choice for players without a saved preference. Poses and the
    /// comparison baseline still start with nothing selected.
    pub fn recommended() -> Self {
        use Experiment::*;
        Self::with([Playbar, Controls, Navigation, Search, Queue, Artists, Help, Import])
    }

    /// Nothing is tried.
    pub const fn none() -> Self {
        Self { on: false, chosen: 0, listening_style: ListeningStyle::Sleeve }
    }

    /// All of `chosen`, switched on if there are any.
    pub fn with(chosen: impl IntoIterator<Item = Experiment>) -> Self {
        let chosen = chosen.into_iter().fold(0, |all, e| all | e.bit());
        Self { on: chosen != 0, chosen, listening_style: ListeningStyle::Sleeve }
    }

    /// Reads `all`, or keys with commas between them. The error names the key
    /// that nobody knows.
    pub fn parse(list: &str) -> Result<Self, String> {
        if list.trim() == "all" {
            return Ok(Self::with(Experiment::ALL));
        }
        let keys = list.split(',').map(str::trim).filter(|k| !k.is_empty());
        let mut tried = Self::none();
        for key in keys {
            if let Some(style) = ListeningStyle::from_key(key) {
                tried.select_listening(style);
            } else {
                tried.set(Experiment::from_key(key).ok_or_else(|| key.to_owned())?, true);
            }
        }
        tried.switch(true);
        Ok(tried)
    }

    pub fn select_listening(&mut self, style: ListeningStyle) {
        self.listening_style = style;
        self.set(Experiment::Listening, true);
        self.on = true;
    }

    pub fn chosen(self, e: Experiment) -> bool {
        self.chosen & e.bit() != 0
    }

    /// How many are chosen.
    pub fn count(self) -> usize {
        self.chosen.count_ones() as usize
    }

    /// Whether the player behaves in the new way.
    pub fn active(self, e: Experiment) -> bool {
        self.on && self.chosen(e)
    }

    /// Records a choice, and leaves the switch alone, unless none is left.
    pub fn set(&mut self, e: Experiment, chosen: bool) {
        if chosen {
            self.chosen |= e.bit();
        } else {
            self.chosen &= !e.bit();
            self.on &= self.chosen != 0;
        }
    }

    /// One was clicked in the panel. What somebody chooses they want to see, so
    /// that turns the switch on as well.
    pub fn toggle(&mut self, e: Experiment) {
        let chosen = !self.chosen(e);
        self.set(e, chosen);
        self.on |= chosen;
    }

    /// Goes to the other side. Without a choice both sides are the same, and it
    /// stays on the player as it is. Returns whether it went.
    pub fn switch(&mut self, on: bool) -> bool {
        let on = on && self.chosen != 0;
        std::mem::replace(&mut self.on, on) != on
    }

    /// What behaves differently after a change from `before`, and how it does now.
    pub fn changed(self, before: Self) -> impl Iterator<Item = (Experiment, bool)> {
        let now = move |e| (e, self.active(e));
        Experiment::ALL.into_iter().filter(move |e| self.active(*e) != before.active(*e)).map(now)
    }
}

// ---------------------------------------------------------------- places

const WIDTH: f32 = 360.0;
/// Over the switches, and each of them with what is under it.
const HEAD: f32 = 52.0;
const SWITCH: (f32, f32) = (36.0, 10.0);
const ROW: f32 = 46.0;
const FOOT: f32 = 48.0;
const SIDE: f32 = 14.0;
/// From the header to the panel, and what is left free under it at least.
const GAP: f32 = 8.0;

/// Where the parts of the panel stand, in window coordinates. It hangs under the
/// header at the right and leaves the rest of the window in sight, since that is
/// what is compared.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelLayout {
    pub panel: Rect,
    /// What the window is made of, over the switch, with its key beside it. By
    /// itself it stands where the switch does.
    pub finish: Rect,
    /// The switch, and the key beside it.
    pub switch: Rect,
    /// Where the rows show. They scroll in it.
    pub rows: Rect,
    pub row: f32,
    /// Under the rows, for all of them.
    pub foot: Rect,
}

/// The panel in `f`, or only its switch where it is not `open`.
pub fn panel_layout(f: &Frame, open: bool) -> PanelLayout {
    let inset = f.header_inset().min(f.w * 0.04);
    let w = WIDTH.min(f.w - 2.0 * inset).max(0.0);
    let y = f.header_top() + f.header_button() + 6.0 + GAP;
    let line = SWITCH.0 + SWITCH.1;
    let around = HEAD + 2.0 * line + FOOT;
    let room = (f.h - y - GAP - around).max(ROW);
    // Under the row of Listening stand its views.
    let views = tiles_height(w - 2.0 * SIDE, ListeningStyle::ALL.len());
    let rows = (Experiment::ALL.len() as f32 * ROW + views).min(room);
    let (h, head) = if open { (around + rows, HEAD) } else { (SWITCH.0 + 2.0 * SIDE, SIDE - line) };
    let panel = Rect { x: (f.w - inset - w).round(), y, w, h };
    let inner = |y: f32, h: f32| Rect { x: panel.x + SIDE, y: panel.y + y, w: panel.w - 2.0 * SIDE, h };
    let finish = inner(if open { head } else { SIDE }, SWITCH.0);
    let under = head + 2.0 * line;
    PanelLayout { panel, finish, switch: inner(head + line, SWITCH.0), rows: inner(under, rows), row: ROW, foot: inner(under + rows, FOOT) }
}

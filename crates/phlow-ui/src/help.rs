//! The sheet of shortcuts: what it lists, and where its parts stand. What it
//! says is tested against the keys themselves, in `root/tests/help.rs`.

use crate::header::{Rect, SETTINGS_KEY};
use crate::layout::Frame;
use crate::listening::popover_close;

/// The keys, and what they do: first those that browse, then those that play.
/// "/" with spaces stands between keys of which one does.
pub const SHORTCUTS: &[(&str, &str)] = &[
    ("1 / 2 / 3", "Albums, Artists, Songs"),
    ("← / →", "Previous / next album"),
    ("PgUp / PgDn", "Skip ten, or a page"),
    ("Home / End", "First or last"),
    ("↑ / ↓", "Move through list"),
    ("Enter", "Open or play"),
    // M, Q and F jump only with Shift. The other letters do without it too.
    ("Shift A–Z", "Jump to album"),
    ("/", "Search"),
    ("Tab", "Next control"),
    ("Space", "Play or pause"),
    ("Shift ← →", "Previous / next song"),
    ("M", "Mute or unmute"),
    ("Q", "Show or focus queue"),
    ("F", "Listening mode"),
    ("Del", "Remove from queue"),
    ("F8", "Glass or flat"),
    ("F9 / F10", "Compare experiments"),
    (SETTINGS_KEY, "Settings"),
    ("?", "Keyboard shortcuts"),
    ("Esc", "Close or go back"),
];

/// In the artwork views the transport has the keyboard. Keep the same
/// number of rows so the sheet uses the same layout in every view.
pub(crate) const ARTWORK_SHORTCUTS: [(&str, &str); SHORTCUTS.len()] = [
    ("V", "Next listening view"),
    ("Space", "Play or pause"),
    ("← / →", "Seek five seconds"),
    ("PgUp / PgDn", "Seek 30 seconds"),
    ("Home / End", "Start or end of song"),
    ("B", "Back after a jump"),
    ("Shift ← →", "Previous / next song"),
    ("↑ / ↓", "Adjust volume"),
    ("M", "Mute or unmute"),
    ("Q", "Open queue"),
    ("F", "Leave Listening"),
    ("1 / 2 / 3", "Albums, Artists, Songs"),
    ("/", "Search"),
    ("Tab", "Next control"),
    ("Enter", "Use focused control"),
    ("F8", "Glass or flat"),
    ("F9 / F10", "Compare, choose artwork"),
    (SETTINGS_KEY, "Settings"),
    ("?", "Keyboard shortcuts"),
    ("Esc", "Cancel or go back"),
];

/// The keys of a row of [`SHORTCUTS`], one by one: those that each do it, and in
/// each those that are pressed together, where the first holds for the others.
pub fn keycaps(keys: &str) -> Vec<Vec<&str>> {
    keys.split(" / ").map(|one| one.split(' ').collect()).collect()
}

/// Where the keyboard is while the sheet is open over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Under {
    Albums,
    Artists,
    Songs,
    Listening,
    Queue,
}

/// Whether the `keys` of a row do anything there. Those that do not stay on the
/// sheet, quieter: it says what they are for elsewhere.
pub fn useful(keys: &str, under: Under) -> bool {
    match keys {
        "← / →" | "Shift A–Z" => under == Under::Albums,
        "1 / 2 / 3" | "/" | "F" => under != Under::Queue,
        "Del" => matches!(under, Under::Queue | Under::Listening),
        _ => true,
    }
}

/// Height of a row.
pub const ROW_HEIGHT: f32 = 38.0;
/// Width of the keys of a row, which stand at its right end, and the space
/// between them and its words.
pub const KEYS_WIDTH: f32 = 112.0;
pub const KEYS_GAP: f32 = 12.0;

const MAX_WIDTH: f32 = 680.0;
/// What is left free beside the sheet, and over and under it.
const MARGIN: (f32, f32) = (16.0, 24.0);
const HEADER_HEIGHT: f32 = 56.0;
const SIDE: f32 = 20.0;
const END: f32 = 12.0;
/// From this width on there are two columns, with this between them.
const TWO_COLUMNS: f32 = 600.0;
const COLUMN_GAP: f32 = 24.0;
/// What is left free between it and the index, where it stands under a cover.
const OVER_INDEX: f32 = 12.0;

/// Where the parts of the sheet stand, in window coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct HelpLayout {
    pub panel: Rect,
    /// The button that closes it.
    pub close: Rect,
    /// Where the rows show. They scroll in it.
    pub body: Rect,
    /// The rows, from the top left of the body while it shows its top.
    pub rows: Vec<Rect>,
    /// How high they are together.
    pub content: f32,
}

/// In the middle of the window. Where `records` show it leaves the cover in
/// front free, if there is room for all of it under that.
pub fn help_layout(f: &Frame, records: bool) -> HelpLayout {
    let w = MAX_WIDTH.min(f.w - 2.0 * MARGIN.0).max(0.0);
    let columns = if w >= TWO_COLUMNS { 2 } else { 1 };
    let column = (w - 2.0 * SIDE - (columns - 1) as f32 * COLUMN_GAP) / columns as f32;
    let long = SHORTCUTS.len().div_ceil(columns);
    let content = long as f32 * ROW_HEIGHT;
    let h = (HEADER_HEIGHT + content + END).min(f.h - 2.0 * MARGIN.1).max(0.0);
    let under_cover = records && f.song_top + h <= f.index_top - OVER_INDEX;
    let y = if under_cover { f.song_top } else { (f.h - h) / 2.0 };
    let panel = Rect { x: ((f.w - w) / 2.0).round(), y: y.round(), w, h };
    let rows = (0..SHORTCUTS.len()).map(|i| Rect {
        x: (i / long) as f32 * (column + COLUMN_GAP),
        y: (i % long) as f32 * ROW_HEIGHT,
        w: column,
        h: ROW_HEIGHT,
    });
    HelpLayout {
        panel,
        close: popover_close(panel),
        body: Rect {
            x: panel.x + SIDE,
            y: panel.y + HEADER_HEIGHT,
            w: w - 2.0 * SIDE,
            h: (h - HEADER_HEIGHT - END).max(0.0),
        },
        rows: rows.collect(),
        content,
    }
}

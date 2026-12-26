//! The index under the songs: a strip with every record's colour in order and a
//! playhead on it, and the letters. Both move the covers.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AccessibleAction, AnyElement, App, Bounds, Context, Corners, CursorStyle, FocusHandle, Hsla,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Orientation,
    ParentElement, Pixels, Role, SharedString, StatefulInteractiveElement, Styled, Task, Window, canvas, div, fill,
    point, px, size,
};
use phlow_library::{ArtistId, Bucket};
use phlow_theme::Tokens;

use super::header_button::{focus_rings, paint_inner_rings};
use super::{PhlowRoot, Tip, hex, shadow, white};
use crate::filing::Filing;
use crate::flat::{apart, lifted};
use crate::glass::hsla;
use crate::header::Rect;
use crate::icons::{Glyph, icon};
use crate::layout::Frame;
use crate::ruler::{BUCKET_COUNT, LetterRow, LetterWindow, FALLBACK_CELL_COLOR, MAX_WINDOW_START, Strip, shaded, show_ruler, strip_runs, strip_runs_of};
use crate::state::View;
use crate::text::{LETTER_WEIGHT, Line, Look, full_line};

/// Height of the strip's target. The band lies in its middle.
const STRIP_HEIGHT: f32 = 18.0;
const BAND: (f32, f32) = (6.0, 6.0);
const BAND_RADIUS: f32 = 2.0;
/// Height of the keyboard's ring around the strip.
const STRIP_RING: f32 = 30.0;
/// Height of the playhead, which stands over the whole strip.
const HEAD: f32 = 20.0;
/// The playhead and its dark edge of 1 px are clear of the ring's 4.
const _: () = assert!(HEAD + 2.0 <= STRIP_RING - 8.0);
/// Top and height of the letters in the index.
pub(super) const LETTERS: (f32, f32) = (22.0, 30.0);
pub(super) const LETTER_SIZE: f32 = 13.0;
pub(super) const LETTER_RADIUS: f32 = 7.0;
const ARROW_SIZE: f32 = 17.0;
/// White of a letter at rest and of an arrow, and what is left of either when
/// it leads nowhere.
pub(super) const LETTER_REST: f32 = 0xA6 as f32 / 255.0;
const ARROW_REST: f32 = 0xB0 as f32 / 255.0;
const DISABLED: f32 = 0.35;
/// How long the album's name stays after the strip was let go.
const NAME_FOR: Duration = Duration::from_millis(700);

/// What the pointer holds.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grip {
    /// The strip, last at this `x`.
    Strip(f32),
    /// The letters, last on this one.
    Letters(u8),
}

/// Everything that decides the strip's cells.
#[derive(Clone, Copy, Debug, PartialEq)]
struct CellKey {
    generation: u64,
    order_rev: u64,
    pixels: u32,
}

/// One colour of the strip, from and to in its device pixels.
type Cell = (u32, u32, Hsla);

/// Where the index was last painted. Presses are measured against it.
#[derive(Clone, Debug)]
struct Placed {
    top: f32,
    /// The records' colours. Artists have none.
    strip: Option<Strip>,
    row: LetterRow,
    /// What stands in place of the letters while the records are filed.
    marks: Vec<(u8, Rect)>,
}

pub(super) struct Ruler {
    /// Focus of the letters: one stop, and the arrow keys walk them.
    pub(super) focus: FocusHandle,
    /// The letter the keyboard is on.
    pub(super) walked: Option<u8>,
    letters: LetterWindow,
    /// The same in the directory, which has its own place in the alphabet.
    names: LetterWindow<ArtistId>,
    grip: Option<Grip>,
    placed: Option<Placed>,
    cells: Option<(CellKey, Rc<[Cell]>)>,
    /// The 27 letters as they are painted, for a theme and a scale.
    lines: Option<((u64, f32), Vec<Line>)>,
    /// Takes the album's name away. Each press replaces it.
    timer: Option<Task<()>>,
}

impl Ruler {
    pub(super) fn new(focus: FocusHandle) -> Self {
        Self {
            focus,
            walked: None,
            letters: LetterWindow::default(),
            names: LetterWindow::default(),
            grip: None,
            placed: None,
            cells: None,
            lines: None,
            timer: None,
        }
    }

    #[cfg(test)]
    pub(super) fn letters(&self) -> &LetterWindow {
        &self.letters
    }

    /// Whether the pointer holds the strip or the letters.
    pub(super) fn held(&self) -> bool {
        self.grip.is_some()
    }

    /// Whether records pass under the pointer on the strip.
    pub(super) fn scrubbing(&self) -> bool {
        matches!(self.grip, Some(Grip::Strip(_)))
    }
}

/// The strip's cells, the playhead and the focus ring.
fn paint_strip(window: &mut Window, b: Bounds<Pixels>, strip: &Strip, cells: &[Cell], head: f32, ring: Option<Hsla>) {
    let scale = window.scale_factor();
    let dev = |v: f32| (v * scale).round();
    let top = dev(b.top().into());
    // Everything is given in whole device pixels, so nothing is rounded twice.
    let rect = |x: f32, y: f32, w: f32, h: f32| Bounds {
        origin: point(px(x / scale), px(y / scale)),
        size: size(px(w / scale), px(h / scale)),
    };
    let left = dev(strip.left());
    let (y, h) = (top + dev(BAND.0), dev(BAND.1));
    let band = rect(left, y, strip.pixels() as f32, h);
    let r = px(BAND_RADIUS);
    window.paint_drop_shadows(
        band,
        Corners::all(r),
        &lifted(vec![
            shadow(hex(0x000000, 0x2E as f32 / 255.0), 0.0, 0.0, 1.0, false),
            shadow(hex(0x040210, 0x1F as f32 / 255.0), 2.0, 4.0, 0.0, false),
        ]),
    );
    let last = strip.pixels();
    // The cells do not overlap, so they need no order among themselves.
    window.paint_layer(|window| {
        for &(from, to, color) in cells {
            let (first, end) = (if from == 0 { r } else { px(0.0) }, if to == last { r } else { px(0.0) });
            let corners = Corners { top_left: first, bottom_left: first, top_right: end, bottom_right: end };
            window.paint_quad(fill(rect(left + from as f32, y, (to - from) as f32, h), color).corner_radii(corners));
        }
    });
    if let Some(ring) = ring {
        // The playhead stands in it whole, with its own dark edge.
        let (across, up) = (px(5.0), px(dev((STRIP_RING - BAND.1) / 2.0) / scale));
        let at = Bounds {
            origin: band.origin - point(across, up),
            size: band.size + size(across * 2.0, up * 2.0),
        };
        paint_inner_rings(window, at, BAND_RADIUS + 5.0, ring);
    }
    let w = dev(2.0);
    let head = rect((head * scale - w / 2.0).round(), top - dev(1.0), w, dev(HEAD));
    window.paint_drop_shadows(
        head,
        Corners::all(px(1.0)),
        &apart(2.0, vec![
            shadow(hex(0x000000, 0.4), 1.0, 3.0, 0.0, false),
            shadow(hex(0x060B12, 0xB0 as f32 / 255.0), 0.0, 0.0, 1.0, false),
        ]),
    );
    window.paint_quad(fill(head, white(1.0)).corner_radii(px(1.0)));
}

/// One letter in the middle of its target, underlined when it is the current one.
pub(super) fn paint_letter(window: &mut Window, cx: &mut App, b: Bounds<Pixels>, line: &Line, color: Hsla, current: bool) {
    let scale = window.scale_factor();
    let dev = |v: f32| (v * scale).round();
    let middle = f32::from(b.center().x);
    let origin = window.pixel_snap_point(point(px(middle - line.width() / 2.0), b.top()));
    line.paint(origin, color, window, cx);
    if current {
        let (w, h) = (dev(14.0), dev(2.0));
        let bounds = Bounds {
            origin: point(
                px((middle * scale - w / 2.0).round() / scale),
                px((dev(b.bottom().into()) - dev(2.0) - h) / scale),
            ),
            size: size(px(w / scale), px(h / scale)),
        };
        window.paint_quad(fill(bounds, white(1.0)).corner_radii(px(1.0)));
    }
}

impl PhlowRoot {
    // ------------------------------------------------------------ drawing

    /// The strip and the letters of the records, or the letters of the artists,
    /// unless there is nothing to choose from. In a very low window they give way
    /// to the one song that is left.
    pub(super) fn ruler_elements(
        &mut self,
        f: &Frame,
        scale: f32,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let left = (f.w - f.reading) / 2.0;
        let strip = Strip::new(left, f.reading, scale);
        let at = Rect { x: strip.left(), y: f.index_top + LETTERS.0, w: strip.width(), h: LETTERS.1 };
        let shown = match self.browse.view() {
            View::Albums { .. } if f.content_scrolls() => None,
            View::Albums { .. } if show_ruler(self.browse.order(&self.snap).len()) => self.bucket_in_front(),
            View::Artists if show_ruler(self.snap.artists.len()) => self.bucket_in_front(),
            _ => None,
        };
        let Some(bucket) = shown else {
            (self.ruler.grip, self.ruler.placed) = (None, None);
            return Vec::new();
        };
        if *self.browse.view() == View::Artists {
            let chosen = self.artist_in_view().map(|a| a.id);
            let row = LetterRow::new(at, f.class, self.ruler.names.follow(chosen, bucket));
            self.ruler.placed = Some(Placed { top: f.index_top, strip: None, row: row.clone(), marks: Vec::new() });
            return vec![self.letters_element(&row, bucket.0, scale, tokens, window, cx)];
        }

        if let Some(filed) = self.browse.filed().cloned() {
            let (row, marks) = self.marks_element(&filed, at, &strip, bucket.0, scale, tokens, window, cx);
            let letters = LetterRow::new(at, f.class, 0);
            self.ruler.placed = Some(Placed { top: f.index_top, strip: Some(strip), row: letters, marks });
            return vec![self.strip_element(f.index_top, &strip, filed.order.len(), tokens, window, cx), row];
        }

        // The letters follow where the covers are going, so that they stand
        // still while records pass on the way there.
        let order = self.browse.order(&self.snap);
        let chosen = order.album(self.browse.album_target as usize).map(|a| &self.snap.albums[a as usize]);
        let start = self.ruler.letters.follow(chosen.map(|a| a.id), chosen.map_or(bucket, |a| a.bucket));
        let row = LetterRow::new(at, f.class, start);
        self.ruler.placed = Some(Placed { top: f.index_top, strip: Some(strip), row: row.clone(), marks: Vec::new() });
        let strip = self.strip_element(f.index_top, &strip, order.len(), tokens, window, cx);
        let letters = self.letters_element(&row, bucket.0, scale, tokens, window, cx);
        vec![strip, letters]
    }

    /// The letter of the record in front, or of the artist in view. While the
    /// records are filed, their groups are counted instead of the letters.
    pub(super) fn bucket_in_front(&self) -> Option<Bucket> {
        if *self.browse.view() == View::Artists {
            return self.artist_in_view().map(|a| a.bucket);
        }
        if let Some(filed) = self.browse.filed() {
            let slot = filed.order.slot(self.browse.front(&self.snap)?)?;
            return filed.group(slot).map(|g| Bucket(g as u8));
        }
        self.browse.front(&self.snap).map(|a| self.snap.albums[a as usize].bucket)
    }

    /// The first record or artist under `letter`, as a place in the order shown.
    fn first_under(&self, letter: u8) -> Option<usize> {
        if *self.browse.view() == View::Artists {
            return self.snap.first_in_bucket_artists(Bucket(letter)).map(|i| i as usize);
        }
        if let Some(filed) = self.browse.filed() {
            return filed.groups.get(letter as usize).map(|g| g.first);
        }
        self.browse.order(&self.snap).first(Bucket(letter))
    }

    /// How many letters there are, or groups.
    fn letter_count(&self) -> u8 {
        match self.browse.filed() {
            Some(filed) if *self.browse.view() != View::Artists => filed.groups.len() as u8,
            _ => BUCKET_COUNT,
        }
    }

    /// The first letter shown, and whether there are more on either side.
    fn page_start(&self) -> u8 {
        if *self.browse.view() == View::Artists { self.ruler.names.start() } else { self.ruler.letters.start() }
    }

    fn turn_page(&mut self, direction: i8) {
        if *self.browse.view() == View::Artists {
            self.ruler.names.page(direction);
        } else {
            self.ruler.letters.page(direction);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn strip_element(
        &mut self,
        top: f32,
        strip: &Strip,
        records: usize,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = CellKey { generation: self.snap.generation, order_rev: self.browse.order_rev, pixels: strip.pixels() };
        let cells = match &self.ruler.cells {
            Some((k, cells)) if *k == key => cells.clone(),
            _ => {
                let order = self.browse.order(&self.snap);
                let runs = match self.browse.filed().filter(|f| f.by == Filing::Colour) {
                    // The colours that they are in order of.
                    Some(filed) => strip_runs_of(order.len(), key.pixels, |slot| {
                        order.album(slot).and_then(|a| filed.colour(a)).unwrap_or(FALLBACK_CELL_COLOR)
                    }),
                    None => strip_runs(&order, &self.snap, key.pixels),
                };
                let color = |c: [u8; 3]| {
                    let c = shaded(c);
                    hex((c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32, 1.0)
                };
                let cells: Rc<[Cell]> = runs.iter().map(|r| (r.x, r.right, color(r.color))).collect();
                self.ruler.cells = Some((key, cells.clone()));
                cells
            }
        };
        let title = self.browse.front(&self.snap).map(|a| self.snap.albums[a as usize].title.clone());
        let title = SharedString::from(title.unwrap_or_default());
        let handle = self.handle(Tip::Strip);
        let ring = (handle.is_focused(window) && self.by_keyboard(window)).then(|| hsla(tokens.focus_ring));
        let (strip, head) = (*strip, strip.playhead(self.stack.pos(), records));
        let slot = self.stack.front().unwrap_or(0);
        let view = cx.entity();
        let step = |by: isize| {
            let view = view.clone();
            move |_: Option<&_>, _: &mut Window, cx: &mut App| view.update(cx, |this, cx| this.step_strip(by, cx))
        };
        let (back, on) = (step(-1), step(1));
        div()
            .id("strip")
            .absolute()
            .left(px(strip.left()))
            .top(px(top))
            .w(px(strip.width()))
            .h(px(STRIP_HEIGHT))
            .track_focus(&handle)
            .role(Role::Slider)
            .accessibility_id("strip")
            .aria_label("Albums by colour")
            .aria_orientation(Orientation::Horizontal)
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value((records - 1) as f64)
            .aria_numeric_value_step(1.0)
            .aria_numeric_value(slot as f64)
            .aria_value(title)
            .aria_keyshortcuts("ArrowLeft ArrowRight Home End")
            .on_a11y_action(AccessibleAction::Decrement, back)
            .on_a11y_action(AccessibleAction::Increment, on)
            .cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    let x = e.position.x.into();
                    this.hold(Grip::Strip(x), window, cx);
                    this.hints.focus(Tip::Strip, true, Instant::now());
                    this.scrub(x, cx);
                }),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |b, _, window, _| {
                        paint_strip(window, b, &strip, &cells, head, ring);
                        // As for the covers: moves and releases count wherever
                        // the pointer is, and only while it holds something.
                        let moved = view.clone();
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                            if phase == gpui::DispatchPhase::Capture {
                                moved.update(cx, |this, cx| this.ruler_moved(e, cx));
                            }
                        });
                        let released = view.clone();
                        window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                            if phase == gpui::DispatchPhase::Capture && e.button == MouseButton::Left {
                                released.update(cx, |this, cx| this.ruler_released(e, cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .into_any_element()
    }

    fn letters_element(
        &mut self,
        row: &LetterRow,
        current: u8,
        scale: f32,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let set = (self.theme_rev, scale);
        if self.ruler.lines.as_ref().is_none_or(|(k, _)| *k != set) {
            let look = Look {
                family: SharedString::from(self.theme.fonts.body.clone()),
                weight: LETTER_WEIGHT,
                size: LETTER_SIZE,
                line: LETTERS.1,
                tracking: 0.0,
            };
            let line = |b: u8| full_line(Bucket(b).glyph().encode_utf8(&mut [0; 4]), &look, window);
            self.ruler.lines = Some((set, (0..BUCKET_COUNT).map(line).collect()));
        }
        let lines = self.ruler.lines.as_ref().map_or(&[][..], |(_, l)| l);
        let artists = *self.browse.view() == View::Artists;
        let start = self.page_start();
        let walked = self.ruler.walked.filter(|_| self.ruler.focus.is_focused(window) && self.by_keyboard(window));
        let at = row.bounds();
        let place = |r: Rect| div().absolute().left(px(r.x - at.x)).top(px(0.0)).w(px(r.w)).h(px(r.h));

        let mut out: Vec<AnyElement> = Vec::with_capacity(BUCKET_COUNT as usize + 2);
        for letter in row.letters() {
            let enabled = self.first_under(letter).is_some();
            let tip = Tip::Letter(letter);
            let lit = letter == current || (enabled && self.hovered == Some(tip));
            let color = white(if lit { 1.0 } else { LETTER_REST } * if enabled { 1.0 } else { DISABLED });
            let line = lines[letter as usize].clone();
            let name = Bucket(letter).glyph().to_string();
            let mut d = place(row.rect(letter))
                .id(("letter", letter as usize))
                .role(Role::Button)
                .aria_label(name)
                .aria_selected(letter == current)
                .child(
                    canvas(
                        |_, _, _| {},
                        move |b, _, window, cx| paint_letter(window, cx, b, &line, color, letter == current),
                    )
                    .absolute()
                    .size_full(),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.hold(Grip::Letters(letter), window, cx);
                        this.pick_letter(letter, cx);
                    }),
                );
            if enabled {
                let chosen = cx.entity();
                d = d
                    .cursor(CursorStyle::PointingHand)
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(tip, *over, cx)))
                    .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                        chosen.update(cx, |this, cx| this.pick_letter(letter, cx));
                    });
            } else {
                d = d.aria_description(if artists { "No artists" } else { "No albums" });
            }
            if walked == Some(letter) {
                d = d.aria_active_descendant().children(focus_rings(LETTER_RADIUS, hsla(tokens.focus_ring)));
            }
            out.push(d.into_any_element());
        }

        let arrows = [
            (Tip::Earlier, Glyph::ChevronLeft, row.earlier(), start > 0, -1),
            (Tip::Later, Glyph::ChevronRight, row.later(), start < MAX_WINDOW_START, 1),
        ];
        for (tip, glyph, rect, enabled, direction) in arrows {
            let Some(rect) = rect else { continue };
            let white = white(match (enabled, self.hovered == Some(tip)) {
                (true, true) => 1.0,
                (true, false) => ARROW_REST,
                (false, _) => ARROW_REST * DISABLED,
            });
            let inset = point(px((rect.w - ARROW_SIZE) / 2.0), px((rect.h - ARROW_SIZE) / 2.0));
            let mut d = place(rect)
                .id(if direction < 0 { "letters-earlier" } else { "letters-later" })
                .role(Role::Button)
                .aria_label(self.tip_text(tip).unwrap_or_default())
                .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(tip, *over, cx)))
                .child(div().absolute().left(inset.x).top(inset.y).child(icon(glyph, ARROW_SIZE, white)));
            if enabled {
                d = d.cursor(CursorStyle::PointingHand).on_click(cx.listener(move |this, _, _, cx| {
                    this.turn_page(direction);
                    cx.notify();
                }));
            }
            out.push(d.into_any_element());
        }

        div()
            .id("letters")
            .absolute()
            .left(px(at.x))
            .top(px(at.y))
            .w(px(at.w))
            .h(px(at.h))
            .track_focus(&self.ruler.focus)
            .role(Role::Toolbar)
            .accessibility_id("letters")
            .aria_label(if artists { "Artists by letter" } else { "Albums by letter" })
            .aria_keyshortcuts("ArrowLeft ArrowRight Home End Enter")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.hints.pointer_down();
                    this.keep_keyboard(window, cx);
                }),
            )
            .children(out)
            .into_any_element()
    }

    // ------------------------------------------------------------ input

    /// A press leaves the keyboard with the covers or the names, so the arrows
    /// browse on and Space plays.
    pub(super) fn keep_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let surface = self.surface().clone();
        window.focus(&surface, cx);
        window.prevent_default();
        cx.notify();
    }

    fn hold(&mut self, grip: Grip, window: &mut Window, cx: &mut Context<Self>) {
        self.hints.pointer_down();
        self.ruler.timer = None;
        self.ruler.grip = Some(grip);
        self.keep_keyboard(window, cx);
    }

    /// The pointer went down on a mark, and may go on to others.
    pub(super) fn press_letter(&mut self, letter: u8, window: &mut Window, cx: &mut Context<Self>) {
        self.hold(Grip::Letters(letter), window, cx);
        self.pick_letter(letter, cx);
    }

    /// Puts the record under the window's `x` in front, whatever was moving.
    fn scrub(&mut self, x: f32, cx: &mut Context<Self>) {
        let records = self.stack.len();
        if let Some(slot) = self.ruler.placed.as_ref().and_then(|p| p.strip?.hit(x, records))
            && self.stack.scrub_to(slot)
        {
            cx.notify();
        }
    }

    /// The pointer that holds the strip was at `last` and is at `x`. Only along
    /// the strip does it bring another record: the keys may have moved on since.
    fn drag_strip(&mut self, last: f32, x: f32, cx: &mut Context<Self>) {
        if x != last {
            self.ruler.grip = Some(Grip::Strip(x));
            self.scrub(x, cx);
        }
    }

    /// Sends the covers to the first record under `letter` in the order shown, or
    /// the keyboard to the first artist.
    pub(super) fn pick_letter(&mut self, letter: u8, cx: &mut Context<Self>) {
        let Some(first) = self.first_under(letter) else { return };
        if *self.browse.view() == View::Artists {
            self.pick_name(first as u32, cx);
        } else {
            self.stack.go_to(first, self.motion_style(), Instant::now());
            cx.notify();
        }
    }

    /// One record back or on, for a screen reader.
    fn step_strip(&mut self, by: isize, cx: &mut Context<Self>) {
        let last = self.stack.len().saturating_sub(1);
        let to = self.stack.target().saturating_add_signed(by).min(last);
        self.stack.go_to(to, self.motion_style(), Instant::now());
        cx.notify();
    }

    fn ruler_moved(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(grip) = self.ruler.grip else { return };
        if e.pressed_button != Some(MouseButton::Left) {
            // The release went somewhere else.
            self.let_go_ruler(cx);
            return;
        }
        let x = f32::from(e.position.x);
        match grip {
            Grip::Strip(last) => self.drag_strip(last, x, cx),
            Grip::Letters(last) => {
                let filed = self.browse.filed().is_some();
                let under = self.ruler.placed.as_ref().and_then(|p| match filed {
                    true => p.marks.iter().find(|(_, r)| (r.x..r.x + r.w).contains(&x)).map(|(mark, _)| *mark),
                    false => Some(p.row.at(x)),
                });
                let Some(letter) = under.filter(|l| *l != last) else { return };
                self.ruler.grip = Some(Grip::Letters(letter));
                self.pick_letter(letter, cx);
            }
        }
    }

    fn ruler_released(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        if let Some(Grip::Strip(last)) = self.ruler.grip {
            self.drag_strip(last, e.position.x.into(), cx);
        }
        self.let_go_ruler(cx);
    }

    /// Ends whatever the pointer was doing here.
    pub(super) fn let_go_ruler(&mut self, cx: &mut Context<Self>) {
        match self.ruler.grip.take() {
            Some(Grip::Strip(_)) => self.name_for_a_moment(cx),
            Some(Grip::Letters(_)) => {}
            None => return,
        }
        cx.notify();
    }

    /// The album's name over the strip goes away in a moment.
    pub(super) fn name_for_a_moment(&mut self, cx: &mut Context<Self>) {
        self.ruler.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NAME_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.hints.blur(Tip::Strip);
                cx.notify();
            });
        }));
    }

    /// The letters got the keyboard: it starts on the one in front.
    pub(super) fn enter_letters(&mut self) {
        if let Some(letter) = self.bucket_in_front() {
            self.walk_to(letter.0, Instant::now());
        }
    }

    fn walk_to(&mut self, letter: u8, now: Instant) {
        self.ruler.walked = Some(letter);
        if *self.browse.view() == View::Artists {
            self.ruler.names.reveal(letter);
        } else if self.browse.filed().is_none() {
            self.ruler.letters.reveal(letter);
        }
        self.hints.focus(Tip::Letter(letter), true, now);
    }

    /// A key while the letters have the keyboard. Returns whether it was theirs.
    pub(super) fn letter_key(&mut self, key: &str, held: bool, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.ruler.walked else { return false };
        let full = |l: &u8| self.first_under(*l).is_some();
        let to = match key {
            "left" => (0..at).rev().find(full),
            "right" => (at + 1..self.letter_count()).find(full),
            "home" => (0..self.letter_count()).find(full),
            "end" => (0..self.letter_count()).rev().find(full),
            "enter" | "space" => {
                if !held {
                    self.pick_letter(at, cx);
                }
                return true;
            }
            _ => return false,
        };
        if let Some(letter) = to {
            self.walk_to(letter, Instant::now());
            cx.notify();
        }
        true
    }

    #[cfg(test)]
    pub(super) fn letters_shown(&self) -> std::ops::Range<u8> {
        self.ruler.placed.as_ref().map_or(0..0, |p| p.row.letters())
    }

    /// Whether the letters are on screen.
    pub(super) fn shown_index(&self) -> bool {
        self.ruler.placed.is_some()
    }

    /// Whether the strip of records is, over the letters.
    pub(super) fn shown_strip(&self) -> bool {
        self.ruler.placed.as_ref().is_some_and(|p| p.strip.is_some())
    }

    /// Where the hint of a part of the index points.
    pub(super) fn ruler_tip_rect(&self, tip: Tip) -> Option<Rect> {
        let Placed { top, strip, row, marks } = self.ruler.placed.as_ref()?;
        match tip {
            Tip::Strip => {
                let x = strip.as_ref()?.playhead(self.stack.pos(), self.stack.len());
                Some(Rect { x, y: *top, w: 0.0, h: STRIP_HEIGHT })
            }
            Tip::Letter(letter) if self.browse.filed().is_some() => marks.iter().find(|(m, _)| *m == letter).map(|(_, r)| *r),
            Tip::Letter(letter) => row.letters().contains(&letter).then(|| row.rect(letter)),
            Tip::Earlier => row.earlier(),
            Tip::Later => row.later(),
            _ => None,
        }
    }
}

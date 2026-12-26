//! The facts under the record in front, each of which files all records around
//! it, the marks that stand on the ruler then, and the neighbours as they change
//! places.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AccessibleAction, AnyElement, Bounds, Context, CursorStyle, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, Pixels, Role, SharedString, StatefulInteractiveElement, Styled, Toggled, Window, canvas, div, fill, point, px,
    size,
};
use phlow_library::{AlbumId, Order};
use phlow_theme::Tokens;

use super::header_button::focus_rings;
use super::ruler::{LETTER_RADIUS, LETTER_REST, LETTER_SIZE, LETTERS, paint_letter};
use super::{Experiment, PhlowRoot, Tip, white};
use crate::caption::sanitize_caption_line;
use crate::flat;
use crate::filing::{
    FACT_PAD, Fact, Filed, Filing, SHORT_SORT, SWATCH, facts, facts_height, place_facts, place_marks, with_facts,
};
use crate::glass::hsla;
use crate::header::Rect;
use crate::layout::{Frame, SizeClass};
use crate::ruler::Strip;
use crate::stack::{MotionStyle, Sleeve};
use crate::state::View;
use crate::text::{BODY_TRACKING, LETTER_WEIGHT, Line, Look, fit_line, full_line};

/// Size of the facts, wide and compact, and their weight at rest and as the
/// order that shows.
const FACT_SIZE: (f32, f32) = (15.0, 14.0);
const FACT_WEIGHT: (f32, f32) = (500.0, 700.0);
const FACT_RADIUS: f32 = 8.0;
/// White of a fact at rest and of the line that says it can be pressed, and
/// what a fact gains under the pointer and while it is pressed.
const FACT_REST: f32 = 0.84;
const FACT_LINE: f32 = 0.34;
const FACT_FILL: (f32, f32) = (0.12, 0.20);

/// How long the neighbours take to change places, and how far they come, in
/// covers. With reduced motion they only fade, and sooner.
const TURN: Duration = Duration::from_millis(280);
const TURN_REDUCED: Duration = Duration::from_millis(160);
const TURN_WAY: f32 = 0.14;

/// Everything that decides how the facts are set.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FactsKey {
    generation: u64,
    album: AlbumId,
    theme_rev: u64,
    scale: f32,
    class: SizeClass,
    left: f32,
    room: f32,
    sorted: Option<Filing>,
    short: bool,
}

/// The library, the order, the theme and the scale that the marks are set for.
type MarksKey = (u64, u64, u64, f32);

/// A fact, its line, and where its target begins and how wide it is.
struct SetFact {
    fact: Fact,
    line: Line,
    x: f32,
    w: f32,
}

/// The order that the last frame showed.
struct Seen {
    by: Filing,
    generation: u64,
    order: Arc<Order>,
    front: usize,
}

/// The neighbours that go, while those of another order come.
#[derive(Clone)]
pub(super) struct Turning {
    pub(super) order: Arc<Order>,
    pub(super) front: usize,
    generation: u64,
    rev: u64,
    since: Instant,
    slides: bool,
}

impl Turning {
    /// How far it is at `now`, slowing down towards the end.
    fn at(&self, now: Instant) -> f32 {
        let time = if self.slides { TURN } else { TURN_REDUCED };
        let t = (now.saturating_duration_since(self.since).as_secs_f32() / time.as_secs_f32()).min(1.0);
        1.0 - (1.0 - t).powi(3)
    }

    /// A neighbour that goes, and how much is left of it. The one in front stays,
    /// and is not one of them.
    pub(super) fn going(&self, s: &Sleeve, cover: f32, now: Instant) -> Option<(Sleeve, f32)> {
        let t = self.at(now);
        let way = if self.slides { cover * TURN_WAY * t } else { 0.0 };
        (s.slot != self.front && t < 0.5).then(|| (Sleeve { x: s.x + way * s.distance.signum(), ..*s }, 1.0 - 2.0 * t))
    }

    /// The same for one that comes. `front` is the slot of the record that stays.
    pub(super) fn coming(&self, s: &Sleeve, front: Option<usize>, cover: f32, now: Instant) -> (Sleeve, f32) {
        if front == Some(s.slot) {
            return (*s, 1.0);
        }
        let t = self.at(now);
        let way = if self.slides { cover * TURN_WAY * (1.0 - t) } else { 0.0 };
        (Sleeve { x: s.x + way * s.distance.signum(), ..*s }, t)
    }
}

#[derive(Default)]
pub(super) struct AlbumFacts {
    /// The facts in this frame, from left to right.
    placed: Vec<(Filing, Rect)>,
    facts: Option<(FactsKey, Rc<[SetFact]>)>,
    /// The words of the ruler, for an order, a theme and a scale.
    marks: Option<(MarksKey, Rc<[Line]>)>,
    /// The fact that the pointer or a key went down on, and whose it was. The
    /// covers may move before it comes up.
    pressed: Option<(Filing, AlbumId)>,
    seen: Option<Seen>,
    turning: Option<Turning>,
}

impl AlbumFacts {
    /// Whether this fact is in the frame.
    pub(super) fn shows(&self, by: Filing) -> bool {
        self.rect(by).is_some()
    }

    pub(super) fn rect(&self, by: Filing) -> Option<Rect> {
        self.placed.iter().find(|(k, _)| *k == by).map(|(_, r)| *r)
    }

    /// Whether the neighbours are changing places.
    pub(super) fn turning(&self) -> Option<&Turning> {
        self.turning.as_ref()
    }
}

impl PhlowRoot {
    /// Filing was turned on or off. Off, the records are in the order of their
    /// titles again, and the one in front stays there.
    pub(super) fn experiment_changed_albums(&mut self, enabled: bool, _: &mut Window, cx: &mut Context<Self>) {
        if !enabled {
            if self.browse.filing() != Filing::Title {
                self.cancel_stack(cx);
                self.follow_stack();
                self.browse.file(Filing::Title, &self.snap);
                self.show_order(cx);
            }
            self.album_facts = AlbumFacts::default();
        }
        cx.notify();
    }

    /// `f` as this view has it: with room for the facts while they show.
    pub(super) fn file_frame(&self, f: Frame) -> Frame {
        if self.files() { with_facts(f).unwrap_or(f) } else { f }
    }

    /// Whether records can be filed here, and there are some to file.
    fn files(&self) -> bool {
        self.experiment(Experiment::Albums) && matches!(self.browse.view(), View::Albums { .. }) && self.snap.albums.len() > 1
    }

    /// What the records that show are in order of. An artist's have an order of
    /// their own, and so has what a search found.
    fn sorted_by(&self) -> Option<Filing> {
        let all = self.browse.active_scope().is_none() && !self.browse.has_search_order();
        all.then(|| self.browse.filing())
    }

    /// Files all records by `by` around `album`, which comes to the front if it is
    /// not there. Where they are so already, they go back to the titles.
    fn refile(&mut self, by: Filing, album: AlbumId, cx: &mut Context<Self>) {
        let Some(album) = self.snap.album_by_id(album) else { return };
        let by = if self.sorted_by() == Some(by) { Filing::Title } else { by };
        if self.sorted_by() == Some(by) {
            return;
        }
        self.cancel_stack(cx);
        if let Some(slot) = self.browse.order(&self.snap).slot(album) {
            self.browse.set_front(slot, &self.snap);
        }
        self.browse.clear_search_order(&self.snap);
        self.browse.set_view(View::Albums { scope: None }, &self.snap);
        self.browse.file(by, &self.snap);
        self.show_order(cx);
    }

    // ------------------------------------------------------------ neighbours

    /// Begins a frame: nothing of the last one can be pressed any more.
    /// Returns whether the neighbours are changing places.
    pub(super) fn advance_shelf(&mut self, now: Instant) -> bool {
        self.album_facts.placed.clear();
        let (rev, generation) = (self.browse.order_rev, self.snap.generation);
        let going = |t: &Turning| t.rev == rev && t.generation == generation && t.at(now) < 1.0;
        self.album_facts.turning = self.album_facts.turning.take().filter(going);
        self.album_facts.turning.is_some()
    }

    /// The covers get `order` with `front` in front. If that is by another fact
    /// than before, its neighbours change places.
    pub(super) fn note_order(&mut self, order: &Arc<Order>, front: usize, now: Instant) {
        if !self.files() {
            self.album_facts.seen = None;
            return;
        }
        let (by, generation) = (self.browse.filing(), self.snap.generation);
        let before = self.album_facts.seen.replace(Seen { by, generation, order: order.clone(), front });
        let Some(before) = before.filter(|b| b.by != by && b.generation == generation) else { return };
        // It is the same record on both sides, or there is nothing to change around.
        let same = before.order.album(before.front) == order.album(front);
        let style = self.motion_style();
        self.album_facts.turning = (same && style != MotionStyle::Off).then(|| Turning {
            order: before.order,
            front: before.front,
            generation,
            rev: self.browse.order_rev,
            since: now,
            slides: style == MotionStyle::Full,
        });
    }

    // ------------------------------------------------------------ facts

    fn set_facts(&mut self, f: &Frame, scale: f32, window: &Window) -> Option<Rc<[SetFact]>> {
        let album = &self.snap.albums[self.browse.front(&self.snap)? as usize];
        let sorted = self.sorted_by();
        let (left, room) = ((f.w - f.reading) / 2.0, f.reading);
        let short = f.song_top - f.cap_top - f.cap_h == SHORT_SORT + 8.0;
        let key = FactsKey {
            generation: self.snap.generation,
            album: album.id,
            theme_rev: self.theme_rev,
            scale,
            class: f.class,
            left,
            room,
            sorted,
            short,
        };
        if let Some((k, set)) = &self.album_facts.facts
            && *k == key
        {
            return Some(set.clone());
        }
        let wide = f.class == SizeClass::Wide;
        let height = if short { SHORT_SORT } else { facts_height(f.class).0 };
        let pad = if wide { FACT_PAD.0 } else { FACT_PAD.1 };
        let look = |by: Filing| Look {
            family: self.theme.fonts.body.clone().into(),
            weight: if sorted == Some(by) { FACT_WEIGHT.1 } else { FACT_WEIGHT.0 },
            size: if wide { FACT_SIZE.0 } else { FACT_SIZE.1 },
            line: height,
            tracking: BODY_TRACKING,
        };
        let swatch = |fact: &Fact| if fact.swatch.is_some() { SWATCH.0 + SWATCH.1 } else { 0.0 };
        let mut known = facts(album, &self.snap, sorted.unwrap_or_default());
        if short && known.len() > 1 {
            let at = known.iter().position(|k| Some(k.by) == sorted);
            let next = known[at.map_or(0, |i| (i + 1) % known.len())].by;
            let order = sorted.map_or(if self.browse.has_search_order() { "relevance" } else { "artist" }, Filing::word);
            let label = format!("Sort by {order}   →   {}", next.word());
            known = vec![Fact { by: next, text: label.into(), swatch: None }];
        }
        let lines: Vec<Line> =
            known.iter().map(|k| full_line(&sanitize_caption_line(&k.text), &look(k.by), window)).collect();
        let widths: Vec<f32> = known.iter().zip(&lines).map(|(k, l)| l.width() + swatch(k)).collect();
        let gives = known.iter().position(|k| k.by == Filing::Genre);
        let boxes = place_facts(&widths, gives, left, room, f.class);
        let set: Rc<[SetFact]> = known
            .into_iter()
            .zip(lines)
            .zip(boxes)
            .enumerate()
            .map(|(i, ((fact, line), (x, w)))| {
                let room = w - 2.0 * pad - swatch(&fact);
                let line = if gives == Some(i) && line.width() > room {
                    fit_line(&sanitize_caption_line(&fact.text), &look(fact.by), room, window)
                } else {
                    line
                };
                SetFact { fact, line, x, w }
            })
            .collect();
        self.album_facts.facts = Some((key, set.clone()));
        Some(set)
    }

    /// The facts of the record in front, between its artist and its songs.
    pub(super) fn fact_elements(&mut self, f: &Frame, scale: f32, tokens: &Tokens, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let space = f.song_top - f.cap_top - f.cap_h - 8.0;
        let height = if space == SHORT_SORT { SHORT_SORT } else { facts_height(f.class).0 };
        if !self.files() || space < SHORT_SORT {
            return Vec::new();
        }
        let (Some(set), Some(album)) = (self.set_facts(f, scale, window), self.front_id()) else { return Vec::new() };
        let y = f.cap_top + f.cap_h + 4.0;
        let sorted = self.sorted_by();
        let mut out = Vec::with_capacity(set.len() + 1);
        for SetFact { fact, line, x, w } in set.iter() {
            let (by, rect) = (fact.by, Rect { x: *x, y, w: *w, h: height });
            // The cycling button has one tab stop even as its next action changes.
            let stop = if height == SHORT_SORT { Filing::Title } else { by };
            self.album_facts.placed.push((stop, rect));
            let on = sorted == Some(by);
            out.push(self.fact_element(fact, line.clone(), rect, on, album, tokens, window, cx));
        }
        if let Some(filed) = self.browse.filed() {
            // Said to a screen reader when it changes.
            let said = SharedString::from(format!("Albums sorted by {}", filed.by.word()));
            out.push(div().id("albums-sorted").absolute().size_0().role(Role::Status).aria_label(said).into_any_element());
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn fact_element(
        &self,
        fact: &Fact,
        line: Line,
        rect: Rect,
        on: bool,
        album: AlbumId,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let by = fact.by;
        let stop = if rect.h == SHORT_SORT { Filing::Title } else { by };
        let tip = Tip::Fact(stop);
        let handle = self.handle(tip);
        let lit = on || self.hovered == Some(tip);
        let ringed = handle.is_focused(window) && self.by_keyboard(window);
        let swatch = fact.swatch;
        let says = match by {
            _ if rect.h == SHORT_SORT => format!("Sort by {}", by.word()),
            Filing::Title => "A to Z, sort by title".to_owned(),
            by => format!("{}, sort by {}", fact.text, by.word()),
        };
        let group = SharedString::from(by.word());
        div()
            .id(("fact", stop as usize))
            .group(group.clone())
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.w))
            .h(px(rect.h))
            .track_focus(&handle)
            .role(Role::Button)
            .aria_label(says)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .cursor(CursorStyle::PointingHand)
            .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(tip, *over, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.hints.pointer_down();
                    this.album_facts.pressed = Some((by, album));
                    this.keep_keyboard(window, cx);
                }),
            )
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, _| {
                if !e.is_held && matches!(e.keystroke.key.as_str(), "enter" | "space") {
                    this.album_facts.pressed = Some((by, album));
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some((by, album)) = this.album_facts.pressed.take() {
                    this.refile(by, album, cx);
                }
            }))
            .child(
                div()
                    .id("lit")
                    .absolute()
                    .size_full()
                    .rounded(px(flat::corner(FACT_RADIUS)))
                    .group_hover(group.clone(), |s| s.bg(white(FACT_FILL.0)))
                    .group_active(group, |s| s.bg(white(FACT_FILL.1))),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |b, _, window, cx| paint_fact(window, cx, b, &line, swatch, lit, on),
                )
                .absolute()
                .size_full(),
            )
            .children(ringed.then(|| focus_rings(FACT_RADIUS, hsla(tokens.focus_ring))).into_iter().flatten())
            .into_any_element()
    }

    /// What the hint of a fact says.
    pub(super) fn fact_tip(&self, by: Filing) -> Option<SharedString> {
        if self.album_facts.rect(by)?.h == SHORT_SORT {
            let next = self.album_facts.facts.as_ref()?.1.first()?.fact.by;
            return Some(format!("Sort by {}", next.word()).into());
        }
        let sorted = self.sorted_by();
        let text = match by {
            Filing::Title if sorted == Some(Filing::Title) => "Sorted by title".to_owned(),
            Filing::Title => "Back to A–Z".to_owned(),
            by if sorted == Some(by) => format!("Sorted by {}. Click for A–Z", by.word()),
            by => format!("Sort by {} around this album", by.word()),
        };
        let set = self.album_facts.facts.as_ref().and_then(|(_, set)| set.iter().find(|s| s.fact.by == by))?;
        // A genre that is cut stands there whole.
        Some(if set.line.cut { format!("{}. {text}", sanitize_caption_line(&set.fact.text)).into() } else { text.into() })
    }

    // ------------------------------------------------------------ marks

    /// The marks of the ruler while the records are filed: the word of each group
    /// under its first record. Returns also where they stand.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn marks_element(
        &mut self,
        filed: &Filed,
        at: Rect,
        strip: &Strip,
        current: u8,
        scale: f32,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Vec<(u8, Rect)>) {
        let key = (filed.generation, self.browse.order_rev, self.theme_rev, scale);
        let lines = match &self.album_facts.marks {
            Some((k, lines)) if *k == key => lines.clone(),
            _ => {
                let look = Look {
                    family: self.theme.fonts.body.clone().into(),
                    weight: LETTER_WEIGHT,
                    size: LETTER_SIZE,
                    line: LETTERS.1,
                    tracking: 0.0,
                };
                let lines: Rc<[Line]> = filed.groups.iter().map(|g| full_line(&g.name, &look, window)).collect();
                self.album_facts.marks = Some((key, lines.clone()));
                lines
            }
        };
        const PAD: f32 = 7.0;
        let walked = self.ruler.walked.filter(|_| self.ruler.focus.is_focused(window));
        let widths: Vec<f32> = lines.iter().map(|l| (l.width() + 2.0 * PAD).ceil().max(28.0)).collect();
        let records = filed.order.len().max(1) as f32;
        // The word begins where its records do, and the target a little before.
        let starts: Vec<f32> =
            filed.groups.iter().map(|g| strip.left() + strip.width() * g.first as f32 / records - PAD).collect();
        let always: Vec<usize> = walked.into_iter().chain([current]).map(usize::from).filter(|g| *g < lines.len()).collect();
        let ends = (at.x - PAD, at.x + at.w + PAD);
        let placed: Vec<(u8, Rect)> = place_marks(&widths, &starts, &filed.groups, &always, ends)
            .into_iter()
            .map(|(i, x)| (i as u8, Rect { x, y: at.y, w: widths[i], h: at.h }))
            .collect();
        let walked = walked.filter(|_| self.by_keyboard(window));
        let marks: Vec<AnyElement> = placed
            .iter()
            .map(|&(mark, r)| {
                let tip = Tip::Letter(mark);
                let (line, now) = (lines[mark as usize].clone(), mark == current);
                let color = white(if now || self.hovered == Some(tip) { 1.0 } else { LETTER_REST });
                let chosen = cx.entity();
                let mut d = div()
                    .id(("mark", mark as usize))
                    .absolute()
                    .left(px(r.x - at.x))
                    .top(px(0.0))
                    .w(px(r.w))
                    .h(px(r.h))
                    .role(Role::Button)
                    .aria_label(SharedString::from(filed.groups[mark as usize].name.to_string()))
                    .aria_selected(now)
                    .cursor(CursorStyle::PointingHand)
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(tip, *over, cx)))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.press_letter(mark, window, cx)))
                    .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                        chosen.update(cx, |this, cx| this.pick_letter(mark, cx));
                    })
                    .child(
                        canvas(|_, _, _| {}, move |b, _, window, cx| paint_letter(window, cx, b, &line, color, now))
                            .absolute()
                            .size_full(),
                    );
                if walked == Some(mark) {
                    d = d.aria_active_descendant().children(focus_rings(LETTER_RADIUS, hsla(tokens.focus_ring)));
                }
                d.into_any_element()
            })
            .collect();
        let row = div()
            .id("marks")
            .absolute()
            .left(px(at.x))
            .top(px(at.y))
            .w(px(at.w))
            .h(px(at.h))
            .track_focus(&self.ruler.focus)
            .role(Role::Toolbar)
            .accessibility_id("marks")
            .aria_label(SharedString::from(format!("Albums by {}", filed.by.word())))
            .aria_keyshortcuts("ArrowLeft ArrowRight Home End Enter")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.hints.pointer_down();
                    this.keep_keyboard(window, cx);
                }),
            )
            .children(marks)
            .into_any_element();
        (row, placed)
    }
}

/// One fact in the middle of its target. The line under it says that it can be
/// pressed, and a strong one that the records are in this order.
fn paint_fact(window: &mut Window, cx: &mut gpui::App, b: Bounds<Pixels>, line: &Line, swatch: Option<[u8; 3]>, lit: bool, on: bool) {
    let scale = window.scale_factor();
    let dev = |v: f32| (v * scale).round() / scale;
    let square = if swatch.is_some() { SWATCH.0 + SWATCH.1 } else { 0.0 };
    let left = dev(f32::from(b.left()) + (f32::from(b.size.width) - line.width() - square) / 2.0);
    let top = f32::from(b.top());
    if let Some(c) = swatch {
        let side = dev(SWATCH.0);
        let at = Bounds {
            origin: point(px(left), px(dev(top + (f32::from(b.size.height) - side) / 2.0))),
            size: size(px(side), px(side)),
        };
        // The ring keeps a dark colour visible in a dark room.
        window.paint_quad(fill(at.dilate(px(1.0 / scale)), white(0.55)).corner_radii(px(if flat::on() { 1.5 } else { 3.5 })));
        window.paint_quad(fill(at, super::hex(u32::from_be_bytes([0, c[0], c[1], c[2]]), 1.0)).corner_radii(px(if flat::on() { 1.0 } else { 3.0 })));
    }
    let text = left + square;
    let origin = window.pixel_snap_point(point(px(text), b.top()));
    line.paint(origin, white(if lit { 1.0 } else { FACT_REST }), window, cx);
    let (thick, strength) = if on { (2.0, 1.0) } else { (1.0, if lit { 0.8 } else { FACT_LINE }) };
    let under = Bounds {
        origin: point(px(text), px(dev(top + line.baseline() + 4.0))),
        size: size(px(line.width()), px((thick * scale).round().max(1.0) / scale)),
    };
    window.paint_quad(fill(under, white(strength)));
}

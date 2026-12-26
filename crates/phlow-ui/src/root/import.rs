//! The import experiment in the window. One rule: a record that can play is in
//! colour, and one that cannot is in ink. What the scan is doing is said in one
//! line in the header, or in the middle while there is no music at all.
//!
//! It knows only what the scanner says. A record is in ink when the last scan
//! did not find the folder of any of its songs. One that is not read yet is not
//! known, so it is not there; it develops from ink to colour when it comes.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, AppContext, Bounds, Context, Corners, CursorStyle, Div, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, ParentElement, RenderImage, Role, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Task, Window, div, fill, point, prelude::FluentBuilder, px, size,
};
use phlow_library::{AlbumId, CoverKey, LibraryCmd, LibraryEvent, Order};
use phlow_theme::Tokens;

use super::header_button::focus_rings;
use super::overlays::PanelSpot;
use super::stack::{Face, paint_sprite};
use super::{Experiment, PhlowRoot, RoomField, rgb8, white};
use crate::art::{bake_reflection, from_render, to_render};
use crate::flat;
use crate::glass::{GlassKind, HOVER_FILL, Panel, RoomSample, glass_panel, hsla, layer, pad_edges, radius, sheet_scrim};
use crate::header::{Control, Rect};
use crate::icons::{Glyph, icon};
use crate::import::{Ask, Feedback, Note, Notice, away, count, file_words};
use crate::ink::{WET, blank_record, ink};
use crate::layout::Frame;
use crate::stack::{Painted, Sprite, StackPose};
use crate::state::View;

/// How long a record takes to develop from ink to colour.
const DEVELOP: Duration = Duration::from_millis(850);
/// How long after a record came it still does so when it is first seen. Later
/// ones are simply there, or paging through a new library would flicker.
const FRESH: Duration = Duration::from_secs(4);
/// Covers in ink kept beyond those in this frame.
const KEPT: usize = 28;
/// What is left of the room light behind a record in ink.
const INK_LIGHT: f32 = 0.22;
/// Space beside the note in the header, and its least and greatest width there.
const NOTE_GAP: f32 = 16.0;
const NOTE_WIDTHS: (f32, f32) = (300.0, 680.0);
/// The dots under the words: how many, their side, and how far apart they are.
const DOTS: (usize, f32, f32) = (40, 2.0, 4.0);
/// Files that the list names for each cause.
const NAMED: usize = 200;

/// While its ink is not there, a sleeve is flat.
const BLANK: Painted<Arc<RenderImage>> = Painted { face: None, dim: None, mirror: None };

/// A cover in ink, with the frame that last showed it.
struct Print {
    art: Painted<Arc<RenderImage>>,
    shown: u64,
}

/// The buttons that this puts in the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Button {
    Ask(Ask),
    PutAway,
    CloseList,
}

/// What the last sort of the records was for.
type Sorted = (u64, Vec<PathBuf>);

pub(super) struct Scans {
    pub(super) feed: Feedback,
    /// The records in ink.
    away: HashSet<AlbumId>,
    sorted: Option<Sorted>,
    prints: HashMap<CoverKey, Print>,
    printing: HashSet<CoverKey>,
    /// Covers that this frame wanted in ink.
    wanted: Vec<CoverKey>,
    frame: u64,
    /// Records that have just become playable, and since when they develop.
    fresh: HashMap<AlbumId, Option<Instant>>,
    fresh_until: Option<Instant>,
    /// The blank record in ink and in the accent of a theme.
    record: Option<([u8; 3], Arc<RenderImage>, Arc<RenderImage>)>,
    baking: bool,
    timer: Option<Task<()>>,
    /// The list of unread files is open, and what had the keyboard before.
    list: Option<Option<FocusHandle>>,
    scroll: ScrollHandle,
    ask: FocusHandle,
    put_away: FocusHandle,
    close: FocusHandle,
}

impl Scans {
    pub(super) fn new(cx: &mut App) -> Self {
        // After the header, before what is under it.
        let stop = || cx.focus_handle().tab_index(Control::ALL.len() as isize).tab_stop(true);
        Self {
            feed: Feedback::default(),
            away: HashSet::new(),
            sorted: None,
            prints: HashMap::new(),
            printing: HashSet::new(),
            wanted: Vec::new(),
            frame: 0,
            fresh: HashMap::new(),
            fresh_until: None,
            record: None,
            baking: false,
            timer: None,
            list: None,
            scroll: ScrollHandle::new(),
            ask: stop(),
            put_away: stop(),
            close: stop(),
        }
    }

    #[cfg(test)]
    pub(super) fn put_away_handle(&self) -> FocusHandle {
        self.put_away.clone()
    }

    fn handle(&self, b: Button) -> &FocusHandle {
        match b {
            Button::Ask(_) => &self.ask,
            Button::PutAway => &self.put_away,
            Button::CloseList => &self.close,
        }
    }
}

fn placed(d: Div, r: Rect) -> Div {
    d.absolute().left(px(r.x)).top(px(r.y)).w(px(r.w)).h(px(r.h))
}

fn words(text: impl Into<SharedString>, size: f32, weight: f32) -> Div {
    div().text_size(px(size)).line_height(px((size * 1.4).round())).font_weight(FontWeight(weight)).child(text.into())
}

impl PhlowRoot {
    /// From here on a first import shows its first records before it is done, or
    /// no longer. What is there already stays.
    pub(super) fn experiment_changed_import(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.library.show_early(enabled);
        if enabled {
            self.wake_note(Instant::now(), cx);
        } else {
            self.close_unread(window, cx);
            let scans = &mut self.scans;
            scans.timer = None;
            scans.sorted = None;
            scans.away.clear();
            scans.fresh.clear();
            for print in std::mem::take(&mut scans.prints).into_values() {
                self.graveyard.extend([print.art.face, print.art.dim, print.art.mirror].into_iter().flatten());
            }
            self.graveyard.extend(self.scans.record.take().into_iter().flat_map(|(_, a, b)| [a, b]));
        }
        cx.notify();
    }

    /// The library said something. It is followed also while the experiment is
    /// off, so that turning it on shows how things are.
    pub(super) fn hear_library(&mut self, e: &LibraryEvent, now: Instant, cx: &mut Context<Self>) {
        let empty = self.snap.albums.is_empty();
        match e {
            LibraryEvent::ScanProgress(p) => self.scans.feed.progress(*p, empty, now),
            LibraryEvent::ScanFinished(r) => self.scans.feed.finished(r, now),
            LibraryEvent::Error(words) if !phlow_library::is_warning(words) => self.scans.feed.failed(words, now),
            LibraryEvent::Snapshot(s) => {
                if self.scans.feed.first_import() {
                    let new = s.albums.iter().map(|a| a.id).filter(|id| self.snap.album_by_id(*id).is_none());
                    self.develop(new.collect(), now);
                }
                return;
            }
            _ => return,
        }
        if self.experiment(Experiment::Import) {
            self.wake_note(now, cx);
            cx.notify();
        }
    }

    /// Draws again when the note has to change by itself.
    fn wake_note(&mut self, now: Instant, cx: &mut Context<Self>) {
        self.scans.timer = self.scans.feed.next_wake(now).map(|at| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(at.saturating_duration_since(now)).await;
                let _ = this.update(cx, |this, cx| {
                    this.wake_note(Instant::now().max(at), cx);
                    cx.notify();
                });
            })
        });
    }

    // ------------------------------------------------------------ records

    /// Finds the records that are in ink, once for each library and each answer
    /// about its folders.
    pub(super) fn sort_scans(&mut self) {
        if !self.experiment(Experiment::Import) {
            return;
        }
        let (generation, offline) = (self.snap.generation, self.scans.feed.offline());
        if self.scans.sorted.as_ref().is_some_and(|(g, o)| *g == generation && o == offline) {
            return;
        }
        let gone = away(&self.snap, &self.roots, offline);
        self.scans.sorted = Some((generation, offline.to_vec()));
        let before = std::mem::replace(&mut self.scans.away, gone);
        let back = before.into_iter().filter(|id| !self.scans.away.contains(id)).collect();
        self.develop(back, Instant::now());
    }

    /// These records can play from now on.
    fn develop(&mut self, records: Vec<AlbumId>, now: Instant) {
        if records.is_empty() || self.still() || !self.experiment(Experiment::Import) {
            return;
        }
        self.scans.fresh.extend(records.into_iter().map(|id| (id, None)));
        self.scans.fresh_until = Some(now + FRESH);
    }

    /// Whether no song of `album` is there, as far as the last scan knows.
    fn in_ink(&self, album: AlbumId) -> bool {
        self.experiment(Experiment::Import) && self.scans.away.contains(&album)
    }

    /// Whether `album` cannot be played now. Then the queue stays as it is, and
    /// Phlow looks for the folder at once: the drive may have just come back.
    pub(super) fn waits_in_ink(&mut self, album: AlbumId) -> bool {
        let waits = self.in_ink(album);
        if waits {
            self.look_again();
        }
        waits
    }

    pub(super) fn look_again(&mut self) {
        self.scans.feed.asks();
        self.tell_library(LibraryCmd::Rescan);
    }

    /// What is left of the room light: without colour in front there is little.
    pub(super) fn ink_light(&self) -> f32 {
        let front = matches!(self.browse.view(), View::Albums { .. }).then(|| self.browse.front(&self.snap)).flatten();
        if front.is_some_and(|a| self.in_ink(self.snap.albums[a as usize].id)) { INK_LIGHT } else { 1.0 }
    }

    /// Gives the sleeves of `pose` their ink.
    pub(super) fn ink_faces(&mut self, pose: &StackPose, order: &Order, faces: &mut [Face]) {
        if !self.experiment(Experiment::Import) {
            return;
        }
        let now = Instant::now();
        for (s, face) in pose.sleeves.iter().zip(faces) {
            let Some(album) = order.album(s.slot).map(|a| &self.snap.albums[a as usize]) else { continue };
            let scans = &mut self.scans;
            let gone = scans.away.contains(&album.id);
            if !gone && !scans.fresh.contains_key(&album.id) {
                continue;
            }
            // One whose cover cannot be had has nothing to develop.
            let cover = album.cover.filter(|key| !self.covers.is_missing(*key));
            let print = cover.and_then(|key| {
                if let Some(p) = scans.prints.get_mut(&key) {
                    p.shown = scans.frame;
                    return Some(p.art.clone());
                }
                scans.wanted.push(key);
                None
            });
            if gone {
                face.set_ink(print.unwrap_or(BLANK), WET, 1.0);
                continue;
            }
            // It waits for its ink, so that the colour is not there before it.
            let alpha = match (scans.fresh.get_mut(&album.id), &print) {
                (Some(since), Some(_)) => {
                    let t = now.saturating_duration_since(*since.get_or_insert(now)).as_secs_f32() / DEVELOP.as_secs_f32();
                    let left = (1.0 - t).max(0.0);
                    left * left * (3.0 - 2.0 * left)
                }
                _ if cover.is_some() => 1.0,
                _ => 0.0,
            };
            if alpha > 0.0 {
                face.set_ink(print.unwrap_or(BLANK), WET, alpha);
            } else {
                scans.fresh.remove(&album.id);
            }
        }
    }

    /// Whether a record is developing.
    pub(super) fn inking(&self, now: Instant) -> bool {
        self.scans.fresh.values().flatten().any(|since| now < *since + DEVELOP)
    }

    /// After the covers were drawn: makes the ink they lacked, and lets go of
    /// what has not been seen for longest.
    fn print_covers(&mut self, now: Instant, cx: &mut Context<Self>) {
        if self.scans.fresh_until.is_some_and(|until| now >= until) {
            // Those that were seen go on to their end.
            self.scans.fresh.retain(|_, since| since.is_some_and(|at| now < at + DEVELOP));
            self.scans.fresh_until = None;
        }
        for key in std::mem::take(&mut self.scans.wanted) {
            if self.scans.printing.contains(&key) {
                continue;
            }
            // Without a picture yet, it is asked for again once that is there.
            let Some(source) = self.covers.source(key) else { continue };
            self.scans.printing.insert(key);
            let task = cx.background_spawn(async move {
                let inked = ink(&from_render(&source)?);
                let mirror = to_render(pad_edges(&bake_reflection(&inked.face)));
                let (face, dim) = (to_render(inked.face), to_render(pad_edges(&inked.dim)));
                Some(Painted { face: Some(face), dim: Some(dim), mirror: Some(mirror) })
            });
            cx.spawn(async move |this, cx| {
                let art = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.scans.printing.remove(&key);
                    let Some(art) = art.filter(|_| this.experiment(Experiment::Import)) else { return };
                    this.first_paints += [&art.face, &art.dim, &art.mirror].into_iter().flatten().map(|i| i.bytes()).sum::<usize>();
                    let shown = this.scans.frame;
                    this.scans.prints.insert(key, Print { art, shown });
                    cx.notify();
                });
            })
            .detach();
        }
        let scans = &mut self.scans;
        let frame = scans.frame;
        scans.frame += 1;
        if scans.prints.len() > KEPT {
            let mut old: Vec<(u64, CoverKey)> =
                scans.prints.iter().filter(|(_, p)| p.shown < frame).map(|(k, p)| (p.shown, *k)).collect();
            old.sort_unstable();
            old.truncate(scans.prints.len() - KEPT);
            for print in old.iter().filter_map(|(_, key)| scans.prints.remove(key)) {
                self.graveyard.extend([print.art.face, print.art.dim, print.art.mirror].into_iter().flatten());
            }
        }
    }

    // ------------------------------------------------------------ input

    fn press_import(&mut self, b: Button, window: &mut Window, cx: &mut Context<Self>) {
        match b {
            Button::Ask(Ask::LookAgain) => self.look_again(),
            Button::Ask(Ask::SeeUnread) => {
                let back = window.focused(cx);
                self.scans.list = Some(back);
                self.scans.scroll.set_offset(point(px(0.0), px(0.0)));
                window.focus(&self.scans.close.clone(), cx);
            }
            Button::PutAway => {
                if let Some(note) = self.import_note(Instant::now()) {
                    self.scans.feed.put_away(note);
                }
            }
            Button::CloseList => self.close_unread(window, cx),
        }
        cx.notify();
    }

    fn close_unread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(back) = self.scans.list.take() else { return };
        let to = back.unwrap_or_else(|| self.surface().clone());
        window.focus(&to, cx);
        cx.notify();
    }

    /// A key while the list has the keyboard. None goes on to the player, except
    /// Enter and Space, which the button takes.
    fn unread_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        if m.control || m.alt || m.platform || matches!(e.keystroke.key.as_str(), "f8" | "f9" | "f10") {
            return;
        }
        cx.stop_propagation();
        let scroll = &self.scans.scroll;
        let (at, most, page) = (-scroll.offset().y, scroll.max_offset().y, scroll.bounds().size.height * 0.9);
        let to = match e.keystroke.key.as_str() {
            "escape" => return self.close_unread(window, cx),
            "up" => at - px(44.0),
            "down" => at + px(44.0),
            "pageup" => at - page,
            "pagedown" => at + page,
            "home" => px(0.0),
            "end" => most,
            _ => return,
        };
        scroll.set_offset(point(px(0.0), -to.min(most).max(px(0.0))));
        cx.notify();
    }

    /// Gives the keyboard back when the button that had it is gone.
    fn keep_import_focus(&mut self, shown: &[Button], window: &Window, cx: &mut Context<Self>) {
        let scans = &self.scans;
        let there = |h: &FocusHandle| shown.iter().any(|b| scans.handle(*b) == h);
        let lost = [&scans.ask, &scans.put_away, &scans.close].into_iter().any(|h| h.is_focused(window) && !there(h));
        if lost {
            let surface = self.surface().clone();
            window.defer(cx, move |window, cx| window.focus(&surface, cx));
        }
    }

    // ------------------------------------------------------------ drawing

    fn import_note(&self, now: Instant) -> Option<Note> {
        self.scans.feed.note(self.snap.albums.len(), self.scans.away.len(), now)
    }

    /// The line about the library, the middle of an empty window, and the list
    /// of unread files, over the header.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn import_elements(
        &mut self,
        f: &Frame,
        scale: f32,
        room: &RoomSample,
        held: &[RoomField],
        tokens: &Tokens,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !self.experiment(Experiment::Import) {
            return Vec::new();
        }
        self.print_covers(now, cx);
        let (mut out, mut shown) = (Vec::new(), Vec::new());
        // The settings say the same of the folders.
        if self.settings.open {
            self.keep_import_focus(&shown, window, cx);
            return out;
        }
        let covered = self.listening() || self.search.grown(now) || self.searching();
        if self.snap.albums.is_empty() {
            if let Some(notice) = self.scans.feed.notice(&self.roots, self.snap.generation > 0)
                && !self.listening()
            {
                self.bake_record(tokens, cx);
                shown.extend(notice.ask.map(Button::Ask));
                out.extend(self.notice_elements(&notice, f, tokens, window, cx));
            }
        } else if let Some(note) = self.import_note(now).filter(|_| !covered && !(self.shows_table() && self.has_toast())) {
            shown.extend(note.ask().map(Button::Ask));
            shown.extend(note.stays().then_some(Button::PutAway));
            out.push(self.note_element(&note, f, tokens, window, cx));
        }
        if self.scans.list.is_some() {
            if self.scans.feed.troubles().is_empty() {
                // Another scan could read them all.
                self.scans.list = None;
            } else {
                shown.push(Button::CloseList);
                out.push(self.unread_sheet(f, scale, room, held, tokens, now, window, cx));
            }
        }
        self.keep_import_focus(&shown, window, cx);
        out
    }

    /// A button without its face: `corner` for its ring.
    fn import_button(&self, b: Button, corner: f32, tokens: &Tokens, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let (id, name) = match b {
            Button::Ask(Ask::LookAgain) => ("import-look", Ask::LookAgain.words()),
            Button::Ask(Ask::SeeUnread) => ("import-unread", "See which songs could not be read"),
            Button::PutAway => ("import-put-away", "Put this message away"),
            Button::CloseList => ("unread-close", "Close the list"),
        };
        let handle = self.scans.handle(b).clone();
        let ringed = handle.is_focused(window) && self.by_keyboard(window);
        div()
            .id(id)
            .debug_selector(move || id.into())
            .relative()
            .flex_none()
            .rounded(px(flat::corner(corner)))
            .track_focus(&handle)
            .role(Role::Button)
            .accessibility_id(id)
            .aria_label(name)
            .cursor(CursorStyle::PointingHand)
            .on_key_down(|e: &KeyDownEvent, _, cx| {
                // The button takes them when they come up. The covers must not.
                if matches!(e.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.hints.pointer_down();
                    this.keep_keyboard(window, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.press_import(b, window, cx)))
            .when(ringed, |d| d.children(focus_rings(corner, hsla(tokens.focus_ring))))
    }

    /// The words of an action, underlined as a link is.
    fn ask_element(&self, ask: Ask, text: f32, tokens: &Tokens, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        self.import_button(Button::Ask(ask), 4.0, tokens, window, cx)
            .text_color(hsla(tokens.text_primary))
            .underline()
            .hover(|s| s.text_color(hsla(tokens.accent)))
            .child(words(ask.words(), text, 600.0))
    }

    /// Where the note is: between the groups of the header, or in the gap under
    /// it, where only one line fits.
    fn note_spot(&self, f: &Frame) -> (Rect, bool) {
        let hl = self.header_plan(f, self.browse.active_scope().is_some());
        let from = hl.left.x + hl.left.w + NOTE_GAP;
        let edge = if self.one_key() { hl.tools.x } else { hl.search.x };
        let to = hl.controls.iter().map(|(_, r)| r.x).filter(|x| *x > from).fold(edge, f32::min) - NOTE_GAP;
        if to - from >= NOTE_WIDTHS.0 {
            let w = (to - from).min(NOTE_WIDTHS.1);
            return (Rect { x: (from + to - w) / 2.0, y: hl.left.y, w, h: hl.left.h }, true);
        }
        let inset = f.header_inset();
        let y = hl.left.y + hl.left.h - 3.0;
        // The buttons of One Key have no glass around them, so their faces end where the group
        // does. The line stands between them and the cover, and keeps its words off both.
        let under = hl.left.y + hl.left.h;
        let y = if self.one_key() { (under + 2.0).min((under + f.art_top) / 2.0 - 10.0) } else { y };
        (Rect { x: inset, y, w: (f.w - 2.0 * inset).max(0.0), h: 20.0 }, false)
    }

    fn note_element(&self, note: &Note, f: &Frame, tokens: &Tokens, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (at, roomy) = self.note_spot(f);
        let (long, short) = note.words();
        let text = if roomy { 13.0 } else { 12.0 };
        let said = SharedString::from(long.clone());
        let asks = note.ask().map(|ask| self.ask_element(ask, text, tokens, window, cx));
        let close = note.stays().then(|| {
            self.import_button(Button::PutAway, 6.0, tokens, window, cx)
                .size(px(if roomy { 24.0 } else { 18.0 }))
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.bg(white(HOVER_FILL)))
                .child(icon(Glyph::Close, 14.0, hsla(tokens.text_secondary)))
        });
        let line = div()
            .max_w_full()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(words(if roomy { long } else { short }, text, 500.0).min_w(px(0.0)).truncate())
            .children(asks)
            .children(close);
        placed(div(), at)
            .id("import-note")
            .debug_selector(|| "import-note".into())
            .role(if note.done().is_some() { Role::ProgressIndicator } else { Role::Status })
            .aria_label(said)
            .when_some(note.done(), |d, done| {
                d.aria_numeric_value((done * 100.0) as f64).aria_min_numeric_value(0.0).aria_max_numeric_value(100.0)
            })
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .text_color(hsla(tokens.text_primary))
            .child(line)
            .children(note.done().filter(|_| roomy).map(|done| dots(done, tokens)))
            .into_any_element()
    }

    /// Bakes the blank record for this theme.
    fn bake_record(&mut self, tokens: &Tokens, cx: &mut Context<Self>) {
        let colour = rgb8(tokens.accent);
        if self.scans.baking || self.scans.record.as_ref().is_some_and(|(c, ..)| *c == colour) {
            return;
        }
        self.scans.baking = true;
        let task = cx.background_spawn(async move {
            let (ink, colour) = blank_record(colour);
            (to_render(ink), to_render(colour))
        });
        cx.spawn(async move |this, cx| {
            let (ink, coloured) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.scans.baking = false;
                this.first_paints += ink.bytes() + coloured.bytes();
                let old = this.scans.record.replace((colour, ink, coloured));
                this.graveyard.extend(old.into_iter().flat_map(|(_, a, b)| [a, b]));
                cx.notify();
            });
        })
        .detach();
    }

    /// The blank record where the first cover will be, which gets its colour
    /// from the bottom up as the songs are read, and what there is to say.
    fn notice_elements(&self, n: &Notice, f: &Frame, tokens: &Tokens, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let side = f.cover;
        let sleeve = Rect { x: (f.w - side) / 2.0, y: f.art_top, w: side, h: side };
        let r = self.theme.radii.cover;
        let mut out = Vec::new();
        if let Some((_, ink, colour)) = self.scans.record.clone() {
            let done = n.done.clamp(0.0, 1.0);
            let paint = |image: Arc<RenderImage>| layer(move |w, b| paint_sprite(w, b, Corners::all(px(r)), &image));
            // Whole dots, so that none is cut.
            let high = (side * done / 6.0).round() * 6.0;
            let high = if done >= 1.0 { side } else { high.min(side) };
            let filled = div().absolute().left(px(0.0)).bottom(px(0.0)).w(px(side)).h(px(high)).overflow_hidden();
            let whole = div().absolute().left(px(0.0)).bottom(px(0.0)).size(px(side)).child(paint(colour));
            out.push(
                placed(div(), sleeve)
                    .id("import-record")
                    .debug_selector(|| "import-record".into())
                    .when(n.busy, |d| {
                        d.role(Role::ProgressIndicator)
                            .aria_label(SharedString::from(n.title.clone()))
                            .aria_numeric_value((done * 100.0) as f64)
                            .aria_min_numeric_value(0.0)
                            .aria_max_numeric_value(100.0)
                    })
                    .child(paint(ink))
                    .child(filled.child(whole))
                    .into_any_element(),
            );
        }
        let top = f.cap_top;
        let compact = self.compact(f);
        let (title, line) = if compact { (19.0, 13.0) } else { (24.0, 14.0) };
        out.push(
            placed(div(), Rect { x: (f.w - f.reading) / 2.0, y: top, w: f.reading, h: (f.player_top - f.apart - 8.0 - top).max(0.0) })
                .id("import-notice")
                .debug_selector(|| "import-notice".into())
                .role(Role::Status)
                .overflow_hidden()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.0))
                .text_center()
                .child(words(n.title.clone(), title, 650.0).max_w_full())
                .children(n.lines.iter().map(|l| words(l.clone(), line, 450.0).max_w_full().text_color(hsla(tokens.text_secondary))))
                .children(n.ask.map(|ask| self.ask_element(ask, line, tokens, window, cx).mt(px(10.0))))
                .into_any_element(),
        );
        out
    }

    /// The files that could not be read, by what helps. A press on one shows it
    /// in the file manager.
    #[allow(clippy::too_many_arguments)]
    fn unread_sheet(
        &mut self,
        f: &Frame,
        scale: f32,
        room: &RoomSample,
        held: &[RoomField],
        tokens: &Tokens,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let w = (f.w - 24.0).min(620.0);
        let top = f.header_top() + f.header_button() + 18.0;
        let rect = Rect { x: (f.w - w) / 2.0, y: top, w, h: (f.player_top - f.apart - top - 12.0).clamp(160.0, 560.0) };
        let r = radius(&self.theme, GlassKind::Sheet, f.class);
        let overlay = self.overlay(&PanelSpot { kind: GlassKind::Sheet, rect, radius: r }, scale, now, cx);
        let band = (rect.y / f.h.max(1.0), (rect.y + rect.h) / f.h.max(1.0));
        let scrim = sheet_scrim(&self.theme, &self.behind(room, held, band, tokens), band);
        let glass = placed(glass_panel(&Panel { kind: GlassKind::Sheet, radius: r, overlay, scrim }, room, &self.theme), rect);
        let troubles = self.scans.feed.troubles().clone();
        let songs = troubles.iter().map(|t| t.files.len()).sum();
        let title = format!("{} could not be read", count(songs, "song"));
        let quiet = hsla(tokens.text_secondary);

        let groups = troubles.iter().enumerate().map(|(g, t)| {
            let (what, help) = t.cause.words();
            let files = t.files.iter().take(NAMED).enumerate().map(|(i, path)| {
                let ((name, folder), path) = (file_words(path), path.clone());
                div()
                    .id(("unread", g * NAMED + i))
                    .debug_selector(move || format!("unread-{g}-{i}"))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(flat::corner(6.0)))
                    .role(Role::ListItem)
                    .aria_label(SharedString::from(format!("{name}, in {folder}")))
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.bg(white(HOVER_FILL)))
                    .on_click(move |_, _, cx| cx.reveal_path(&path))
                    .child(words(name, 13.0, 500.0).truncate())
                    .child(words(folder, 12.0, 400.0).truncate().text_color(quiet))
            });
            let more = t.files.len().saturating_sub(NAMED);
            div()
                .flex_none()
                .pb(px(18.0))
                .child(words(format!("{what} ({})", t.files.len()), 14.0, 650.0).px(px(8.0)))
                .child(words(help, 13.0, 400.0).px(px(8.0)).pb(px(6.0)).text_color(quiet))
                .children(files)
                .when(more > 0, |d| d.child(words(format!("and {}", count(more, "other")), 13.0, 400.0).px(px(8.0)).text_color(quiet)))
        });
        let close = self
            .import_button(Button::CloseList, 9.0, tokens, window, cx)
            .size(px(36.0))
            .flex()
            .items_center()
            .justify_center()
            .hover(|s| s.bg(white(HOVER_FILL)))
            .child(icon(Glyph::Close, 20.0, hsla(tokens.text_primary)));
        let body = Rect { x: rect.x + 12.0, y: rect.y + 56.0, w: rect.w - 24.0, h: rect.h - 68.0 };
        div()
            .id("unread-sheet")
            .debug_selector(|| "unread-sheet".into())
            .absolute()
            .left(px(0.0))
            .top(px(0.0))
            .size_full()
            .role(Role::Dialog)
            .aria_label(SharedString::from(title.clone()))
            .on_key_down(cx.listener(Self::unread_key))
            .child(div().id("unread-outside").absolute().size_full().occlude().bg(flat::veil(0.4)).on_any_mouse_down(
                cx.listener(|this, _, window, cx| {
                    this.close_unread(window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            ))
            .child(glass.id("unread-glass").occlude())
            .child(
                placed(div(), Rect { x: rect.x + 20.0, y: rect.y + 10.0, w: rect.w - 30.0, h: 40.0 })
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(words(title, 16.0, 650.0).min_w(px(0.0)).truncate())
                    .child(close),
            )
            .child(
                placed(div(), body)
                    .id("unread-list")
                    .role(Role::List)
                    .overflow_y_scroll()
                    .track_scroll(&self.scans.scroll)
                    .children(groups),
            )
            .into_any_element()
    }
}

/// How much is done, as a row of dots: ink on the right, colour on the left.
fn dots(done: f32, tokens: &Tokens) -> Div {
    let (n, side, step) = DOTS;
    let (ink, colour) = (white(0.34), hsla(tokens.accent));
    let lit = (done.clamp(0.0, 1.0) * n as f32).floor() as usize;
    div().relative().flex_none().w(px(n as f32 * step - (step - side))).h(px(side)).child(layer(move |w, b| {
        for i in 0..n {
            let at = Bounds { origin: point(b.left() + px(i as f32 * step), b.top()), size: size(px(side), px(side)) };
            w.paint_quad(fill(at, if i < lit { colour } else { ink }));
        }
    }))
}

//! The album title and artist under the cover, and the two glass buttons that
//! flank the centred caption.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled, Task, Window, canvas, div, point, px,
};
use phlow_audio::{AudioCmd, QueueItem};
use phlow_library::AlbumId;
use phlow_theme::Tokens;

use super::header_button::focus_rings;
use super::overlays::PanelSpot;
use super::{PhlowRoot, RoomField, Tip, wake_at, white};
use crate::flat;
use crate::caption::{
    CAPTION_BUTTON_ICON, ButtonBox, button_boxes, caption_layout, fit_title_for_theme,
    sanitize_caption_line,
};
use crate::glass::{
    CAPTION_HOVER_FILL, CAPTION_ICON, CAPTION_PRESSED_FILL, GlassKind, Panel, RoomSample, caption_scrim, glass_panel,
    hsla, radius,
};
use crate::header::Rect;
use crate::icons::{Glyph, icon};
use crate::layout::{Frame, SizeClass};
use crate::state::{ScopeOrigin, View, queue_for_album};
use crate::text::{ARTIST_TRACKING, Line, Look, TITLE_TRACKING, fit_line, full_line};

/// How long the check stands in for the append icon.
const ADDED_FOR: Duration = Duration::from_millis(900);
/// Captions kept shaped: the one in front and the last few that passed.
const KEPT: usize = 8;
/// White of the artist line.
const QUIET_WHITE: f32 = 0.72;

/// Everything that decides how a caption is set.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TextKey {
    generation: u64,
    album: AlbumId,
    theme_rev: u64,
    scale: f32,
    class: SizeClass,
    room: f32,
}

struct CaptionText {
    title: Line,
    artist: Line,
}

/// An album that was just added to the queue.
struct Added {
    album: AlbumId,
    until: Instant,
}

/// What a press on a caption button is about: the album it was shown for, and
/// whether an artist's records or all of them were showing.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Press {
    album: AlbumId,
    scoped: bool,
}

#[derive(Default)]
pub(super) struct Caption {
    /// Shaped captions, the one in front last.
    texts: Vec<(TextKey, Rc<CaptionText>)>,
    added: Option<Added>,
    /// Takes the check away. Each press replaces it.
    timer: Option<Task<()>>,
    /// What the pointer or a key went down on. The covers may move before it
    /// comes up.
    pressed: Option<Press>,
}

impl Caption {
    fn front(&self) -> Option<&Rc<CaptionText>> {
        self.texts.last().map(|(_, t)| t)
    }

    /// Whether the title and the artist line in front are cut.
    pub(super) fn cut(&self) -> (bool, bool) {
        self.front().map_or((false, false), |t| (t.title.cut, t.artist.cut))
    }

    /// Painted widths of the title and the artist line in front.
    #[cfg(test)]
    pub(super) fn widths(&self) -> (f32, f32) {
        self.front().map_or((0.0, 0.0), |t| (t.title.width(), t.artist.width()))
    }

    /// Whether `album` was added to the queue a moment ago.
    pub(super) fn added(&self, album: Option<AlbumId>, now: Instant) -> bool {
        self.added.as_ref().is_some_and(|a| Some(a.album) == album && now < a.until)
    }
}

impl PhlowRoot {
    /// The album in front.
    pub(super) fn front_id(&self) -> Option<AlbumId> {
        self.browse.front(&self.snap).map(|a| self.snap.albums[a as usize].id)
    }

    /// Sets the caption of the album in front, from the last few if it is there.
    fn caption_text(&mut self, f: &Frame, scale: f32, window: &Window) -> Option<Rc<CaptionText>> {
        let album = &self.snap.albums[self.browse.front(&self.snap)? as usize];
        let room = caption_layout(f).text_width;
        let key = TextKey {
            generation: self.snap.generation,
            album: album.id,
            theme_rev: self.theme_rev,
            scale,
            class: f.class,
            room,
        };
        let texts = &mut self.caption.texts;
        if let Some(i) = texts.iter().position(|(k, _)| *k == key) {
            texts[i..].rotate_left(1);
        } else {
            let set = self.theme.type_scale.set(f.class == SizeClass::Compact);
            let title = sanitize_caption_line(&album.title);
            let mut look = Look {
                family: self.theme.fonts.display.clone().into(),
                weight: set.album_title.weight as f32,
                size: set.album_title.size,
                line: f.title_line,
                tracking: TITLE_TRACKING,
            };
            let (size, _) = fit_title_for_theme(&self.theme, f.class, room, |size| {
                full_line(&title, &Look { size, ..look.clone() }, window).width()
            });
            look.size = size;
            let title = fit_line(&title, &look, room, window);
            let look = Look {
                family: self.theme.fonts.body.clone().into(),
                weight: set.artist_line.weight as f32,
                size: set.artist_line.size,
                line: f.artist_line(),
                tracking: ARTIST_TRACKING,
            };
            let artist = fit_line(&sanitize_caption_line(&album.artist), &look, room, window);
            if texts.len() == KEPT {
                texts.remove(0);
            }
            texts.push((key, Rc::new(CaptionText { title, artist })));
        }
        self.caption.front().cloned()
    }

    /// Title, artist line and both buttons of the album in front.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn caption_elements(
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
        if !matches!(self.browse.view(), View::Albums { .. }) {
            return Vec::new();
        }
        let Some(text) = self.caption_text(f, scale, window) else { return Vec::new() };
        let album = &self.snap.albums[self.browse.front(&self.snap).unwrap_or(0) as usize];
        let (title, artist) = (SharedString::from(album.title.clone()), SharedString::from(album.artist.clone()));
        let songs = !album.tracks.is_empty();
        let c = caption_layout(f);
        let at = |y: f32, h: f32| Rect { x: c.text_left, y, w: c.text_width, h };

        let title_rect = at(f.cap_top, f.title_line);
        let artist_rect = at(f.cap_top + f.title_line, f.artist_line());
        let quiet = white(QUIET_WHITE);
        let mut out = vec![
            self.caption_line(Tip::Title, title_rect, &text.title, title, hsla(tokens.text_primary), tokens, window, cx)
                .role(Role::Heading)
                .aria_level(1)
                .into_any_element(),
            self.caption_line(Tip::ArtistLine, artist_rect, &text.artist, artist, quiet, tokens, window, cx)
                .role(Role::Label)
                .into_any_element(),
        ];

        let r = radius(&self.theme, GlassKind::Caption, f.class);
        let scoped = self.browse.active_scope().is_some();
        let shown = Press { album: album.id, scoped };
        let added = self.caption.added(Some(album.id), now);
        let [left, right] = button_boxes(f, scale);
        let person = (Tip::Artist, if scoped { Glyph::Stack } else { Glyph::Person }, left, true);
        let append = (Tip::Append, if added { Glyph::Check } else { Glyph::Append }, right, songs);
        for (tip, glyph, place, enabled) in [person, append] {
            if self.one_key() {
                let r = flat::corner(super::controls::RADIUS - 2.0);
                let ink = white(if enabled { 0.88 } else { 0.38 });
                let face = div().rounded(px(r)).bg(white(if added && tip == Tip::Append { 0.16 } else { 0.04 }));
                out.push(self.caption_button(tip, shown, place, r, face, (glyph, ink), enabled, tokens, window, cx));
                continue;
            }
            let rect = place.face;
            let overlay = self.overlay(&PanelSpot { kind: GlassKind::Caption, rect, radius: r }, scale, now, cx);
            let band = (rect.y / f.h, (rect.y + rect.h) / f.h);
            let colours = self.behind(room, held, band, tokens);
            let panel = Panel {
                kind: GlassKind::Caption,
                radius: r,
                overlay,
                scrim: caption_scrim(&self.theme, &colours, band),
            };
            let color = if added && tip == Tip::Append { hsla(tokens.focus_ring) } else { white(CAPTION_ICON) };
            let face = glass_panel(&panel, room, &self.theme);
            out.push(self.caption_button(tip, shown, place, r, face, (glyph, color), enabled, tokens, window, cx));
        }
        let below = self.more_tracks(f);
        if below > 0 {
            out.push(
                div()
                    .id("more-tracks")
                    .absolute()
                    .left(px(right.face.x - 4.0))
                    .top(px(right.hit.y + right.hit.h))
                    .w(px(right.face.w + 8.0))
                    .line_height(px(14.0))
                    .text_size(px(12.0))
                    .text_color(hsla(tokens.text_secondary))
                    .text_center()
                    .aria_label(format!("{below} more tracks below"))
                    .child(format!("↓ {below}"))
                    .into_any_element(),
            );
        }
        out.extend(self.fact_elements(f, scale, tokens, window, cx));
        // Said to a screen reader when it appears.
        if added {
            out.push(
                div()
                    .id("album-added")
                    .absolute()
                    .size_0()
                    .role(Role::Status)
                    .aria_label("Album added to queue")
                    .into_any_element(),
            );
        }
        out
    }

    /// One centred line of the caption. A cut one can be rested on, or tabbed
    /// to, for the whole of it.
    #[allow(clippy::too_many_arguments)]
    fn caption_line(
        &self,
        tip: Tip,
        rect: Rect,
        line: &Line,
        full: SharedString,
        color: gpui::Hsla,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let shown = line.clone();
        let left = (rect.w - line.width()) / 2.0;
        let mut d = div()
            .id(if tip == Tip::Title { "album-title" } else { "album-artist" })
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.w))
            .h(px(rect.h))
            .aria_label(full)
            .child(
                canvas(
                    |_, _, _| {},
                    move |b, _, window, cx| {
                        let origin = window.pixel_snap_point(point(b.origin.x + px(left), b.origin.y));
                        if tip == Tip::Title && !flat::on() {
                            shown.paint_shade(origin, window);
                        }
                        shown.paint(origin, color, window, cx);
                    },
                )
                .absolute()
                .size_full(),
            );
        if line.cut {
            let handle = self.handle(tip);
            d = d
                .track_focus(&handle)
                .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(tip, *over, cx)));
            if handle.is_focused(window) && self.by_keyboard(window) {
                d = d.children(focus_rings(4.0, hsla(tokens.focus_ring)));
            }
        }
        d
    }

    /// One 38 px glass face inside its 44 px target.
    #[allow(clippy::too_many_arguments)]
    fn caption_button(
        &self,
        tip: Tip,
        shown: Press,
        place: ButtonBox,
        r: f32,
        face: gpui::Div,
        (glyph, color): (Glyph, gpui::Hsla),
        enabled: bool,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = if tip == Tip::Artist { "caption-artist" } else { "caption-append" };
        let handle = self.handle(tip);
        let ButtonBox { hit, face: at } = place;
        let inset = (at.w - CAPTION_BUTTON_ICON) / 2.0;
        let mut face = face
            .absolute()
            .left(px(at.x - hit.x))
            .top(px(at.y - hit.y))
            .w(px(at.w))
            .h(px(at.h))
            // What the glass gains under the pointer and while pressed.
            .children(enabled.then(|| {
                div()
                    .id("lit")
                    .absolute()
                    .size_full()
                    .rounded(px(r))
                    .group_hover(id, |s| s.bg(white(CAPTION_HOVER_FILL)))
                    .group_active(id, |s| s.bg(white(CAPTION_PRESSED_FILL)))
            }))
            .child(div().absolute().left(px(inset)).top(px(inset)).child(icon(glyph, CAPTION_BUTTON_ICON, color)));
        if handle.is_focused(window) && self.by_keyboard(window) {
            face = face.children(focus_rings(r, hsla(tokens.focus_ring)));
        }
        let mut b = div()
            .id(id)
            .group(id)
            .absolute()
            .left(px(hit.x))
            .top(px(hit.y))
            .w(px(hit.w))
            .h(px(hit.h))
            // The top of the target overlaps the cover rail. A press here
            // belongs to the button, even while the covers are moving.
            .block_mouse_except_scroll()
            .track_focus(&handle)
            .role(Role::Button)
            .accessibility_id(id)
            .aria_label(self.tip_text(tip).unwrap_or_default())
            .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(tip, *over, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.hints.pointer_down();
                    this.caption.pressed = Some(shown);
                    this.keep_keyboard(window, cx);
                }),
            )
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, _| {
                // GPUI clicks when the key comes up. Repeats are still this press.
                if !e.is_held && matches!(e.keystroke.key.as_str(), "enter" | "space") {
                    this.caption.pressed = Some(shown);
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                // A finger presses like the mouse does.
                let on = this.caption.pressed.take();
                // Nothing is left to do for an album that went away.
                let Some((on, album)) = on.and_then(|on| Some((on, this.snap.album_by_id(on.album)?))) else { return };
                match tip {
                    Tip::Artist => this.toggle_artist(album, on.scoped, cx),
                    _ => this.append(album, cx),
                }
            }))
            .child(face);
        if !enabled {
            b = b.opacity(0.38).aria_description("This album has no songs");
        }
        b.into_any_element()
    }

    /// Shows only the records of `album`'s artist, or all of them again if
    /// `scoped`, with that album in front.
    fn toggle_artist(&mut self, album: u32, scoped: bool, cx: &mut Context<Self>) {
        if scoped != self.browse.active_scope().is_some() {
            return; // The library took the artist away meanwhile.
        }
        self.cancel_stack(cx);
        if let Some(slot) = self.browse.order(&self.snap).slot(album) {
            self.browse.set_front(slot, &self.snap);
        }
        if scoped {
            self.browse.set_view(View::Albums { scope: None }, &self.snap);
        } else {
            let artist = self.snap.artists[self.snap.albums[album as usize].artist_idx as usize].id;
            self.browse.open_artist(artist, ScopeOrigin::Albums, &self.snap);
        }
        self.show_order(cx);
    }

    /// Follows the browse state to another order of the records.
    pub(super) fn show_order(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        self.sync_stack(now);
        self.update_room(now, cx);
        cx.notify();
    }

    /// Adds `album` to the end of the queue, once, in its own order.
    fn append(&mut self, album: u32, cx: &mut Context<Self>) {
        let items: Vec<QueueItem> = queue_for_album(&self.snap, album, &mut 0);
        if items.is_empty() {
            return;
        }
        // From here on the queue is the user's: a late opening cue must not replace it.
        self.browse.mark_explicit_playback();
        self.send_queue(AudioCmd::Append(items));
        let until = Instant::now() + ADDED_FOR;
        self.caption.added = Some(Added { album: self.snap.albums[album as usize].id, until });
        self.caption.timer = Some(wake_at(until, cx));
        cx.notify();
    }
}

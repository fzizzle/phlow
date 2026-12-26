//! The place of a listening scene in the window: its ground is a live picture that fills the
//! window, and the sleeve and the words stand on it. The scenes themselves are in `phlow-scenes`.
//! They read what they need from a feed, which is written here once a frame.

mod flight;
mod run;
mod song;
mod words;

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Corners, CursorStyle, ImageId, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement, Pixels, RenderImage, Role, SharedString, StatefulInteractiveElement, Styled, Task, WeakEntity, Window, div, fill, point,
    px, size,
};
use phlow_library::{CoverKey, LibraryCmd};
use phlow_live::{Build, Live, State, wgpu};
use phlow_scenes::{Clock, Feed, Inputs, Layout, Pace, Place, Rect, Scene, Space, Touch, painted_wall, still_water};
use phlow_theme::Tokens;

use self::flight::Flight;
use self::run::Notes;
pub(in crate::root) use self::run::{POSE, SceneRun};
use self::song::{Shown, Songs};
use self::words::{Ink, Lines};
use super::frames::{Frames, allowed};
use super::immersive::Ease;
use crate::experiments::ListeningStyle;
use crate::glass::{hsla, layer, paint_bitmap};
use crate::header::Rect as Area;
use crate::layout::{DRAG_HEIGHT, Frame};
use crate::root::player::Transport;
use crate::root::stack::{paint_flat, paint_sprite};
use crate::root::{PhlowRoot, wake_at};

/// The picture comes over the ordinary ground.
const COME: Duration = Duration::from_millis(300);
/// The words that only show at rest come so slowly, once the playbar has gone.
const SPEAK: Duration = Duration::from_millis(900);
/// With little motion the picture is renewed so often while the song plays.
const RENEW: Duration = Duration::from_secs(1);
const CORNER: f32 = 2.0;
/// The lines on the sleeve of a scene that wants them: white along its top, black along its foot.
const EDGES: (f32, f32) = (0.18, 0.2);
/// The album in the words.
const ALBUM: f32 = 0.88;
/// From so much of the picture on the words are white, as they are on all of it.
const WHITE: f32 = 0.6;
/// Under a sheet that takes this much of the window nobody sees the picture.
const COVERED: f32 = 0.75;
/// The sides of a cover come out so slowly where only its square was there before.
const OPENS: Duration = Duration::from_millis(400);
/// Sleeves that cross over each other at most, when songs follow each other quickly.
const SLEEVES: usize = 3;

/// The one place where a view gets its scene.
fn scene_of(style: ListeningStyle) -> Option<&'static Scene> {
    let scene = match style {
        ListeningStyle::Sleeve | ListeningStyle::Overtones | ListeningStyle::LineByLine => return None,
        ListeningStyle::StillWater => &still_water::SCENE,
        ListeningStyle::PaintedWall => &painted_wall::SCENE,
    };
    #[cfg(test)]
    let scene = inside::SCENE.get().unwrap_or(scene);
    Some(scene)
}

/// The picture and what it hears.
struct On {
    live: Live,
    marker: Arc<RenderImage>,
    feed: Arc<Feed>,
    /// What was said of a failure.
    said: Option<String>,
    _news: Task<()>,
}

impl On {
    fn new(scene: &Scene, inputs: Inputs, notes: Option<&Notes>, cx: &mut Context<PhlowRoot>) -> Self {
        let (send, mut news) = mpsc::unbounded();
        // Both are called from any thread, also while GPUI holds the app.
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = send.unbounded_send(());
        });
        let feed = Feed::new(inputs, wake.clone());
        #[cfg(test)]
        let pretends = Some(inside::KIND.get());
        #[cfg(not(test))]
        let pretends = None;
        let build = on_a_card((scene.build)(feed.clone()), pretends);
        let live = Live::new(notes.map_or(build.clone(), |notes| notes.wrap(build)), wake);
        let mut marker = RenderImage::new(vec![image::Frame::new(image::RgbaImage::new(1, 1))]);
        marker.id = ImageId(live.image_id());
        let news = cx.spawn(async move |this, cx| {
            while let Some(()) = news.next().await {
                if this.update(cx, |this, cx| this.scene_says(cx)).is_err() {
                    return;
                }
            }
        });
        Self { live, marker: Arc::new(marker), feed, said: None, _news: news }
    }
}

/// The same picture, unless the processor does all the drawing, as in a virtual machine without a
/// graphics card. There it fails like any other, so that the sleeve and the words stay.
fn on_a_card(build: Arc<Build>, pretends: Option<wgpu::DeviceType>) -> Arc<Build> {
    Arc::new(move |device, queue| {
        if pretends.unwrap_or_else(|| device.adapter_info().device_type) == wgpu::DeviceType::Cpu {
            return Err(std::io::Error::other("a software renderer draws no scene").into());
        }
        build(device, queue)
    })
}

/// A sleeve, and how far it has come over the one before.
struct Sleeve {
    cover: Option<CoverKey>,
    /// The tone stands in for the cover.
    plain: bool,
    tone: [u8; 3],
    ratio: f32,
    image: Option<Arc<RenderImage>>,
    /// The cover in its own shape, of which `image` is only the square.
    whole: Option<Arc<RenderImage>>,
    /// How far the sides that the square leaves out have come out.
    open: Ease,
    come: Ease,
}

impl Sleeve {
    /// The shape that it has now.
    fn shape(&self, now: Instant) -> f32 {
        if self.whole.is_none() { self.ratio } else { 1.0 + (self.ratio - 1.0) * self.open.at(now) }
    }
}

/// What a listening scene is made of, while one is open.
pub(in crate::root) struct SceneView {
    /// The view that this is. It is still that one while it goes.
    style: Option<ListeningStyle>,
    flight: Option<Flight>,
    /// The sleeves on their way, which pass over the playbar.
    flying: Vec<AnyElement>,
    songs: Songs,
    on: Option<On>,
    /// How far the picture has come over the ordinary ground.
    come: Ease,
    /// The oldest first.
    sleeves: Vec<Sleeve>,
    lines: Lines,
    /// Since when the playbar is away.
    alone: Option<Instant>,
    /// The song that this clock belongs to.
    clock: Option<(u64, Clock)>,
    hand: Option<Touch>,
    press: Option<Touch>,
    pace: Pace,
    /// The window that this pace is for, and its scale.
    paced: (f32, f32, f32),
    frames: Frames,
    /// Something of the app's own was on its way in the last render of it.
    fading: bool,
    /// The last frame of a picture that moves, and when the next one was asked for.
    last: Option<(Instant, Duration)>,
    renew: Option<(Instant, Task<()>)>,
    #[cfg(test)]
    seen: inside::Seen,
}

impl Default for SceneView {
    fn default() -> Self {
        Self {
            style: None,
            flight: None,
            flying: Vec::new(),
            songs: Songs::default(),
            on: None,
            come: Ease::at_rest(0.0),
            sleeves: Vec::new(),
            lines: Lines::default(),
            alone: None,
            clock: None,
            hand: None,
            press: None,
            pace: Pace::default(),
            paced: (0.0, 0.0, 0.0),
            frames: Frames::default(),
            fading: false,
            last: None,
            renew: None,
            #[cfg(test)]
            seen: Default::default(),
        }
    }
}

impl SceneView {
    fn ready(&self) -> bool {
        self.on.as_ref().is_some_and(|on| on.live.state() == State::Ready)
    }

    /// How much of the scene is there while it comes or goes.
    fn way(&self) -> f32 {
        self.flight.map_or(1.0, |flight| flight.way())
    }

    /// How strong the words are that only show at rest.
    fn spoken(&self, still: bool, now: Instant) -> f32 {
        match self.alone {
            None => 0.0,
            Some(_) if still => 1.0,
            Some(since) => {
                let t = (now.saturating_duration_since(since).as_secs_f32() / SPEAK.as_secs_f32()).min(1.0);
                t * t * (3.0 - 2.0 * t)
            }
        }
    }
}

/// Where a scene puts its sleeve and its words. In a low window that can be under the strip at the
/// top that moves the window, on a Mac also under its buttons. Then they get the room below it.
fn under(strip: f32, scene: &Scene, space: &Space) -> Place {
    let place = (scene.place)(space);
    if place.sleeve.y >= strip {
        return place;
    }
    let [w, h] = space.size;
    let mut place = (scene.place)(&Space { size: [w, (h - strip).max(1.0)], bar: (space.bar - strip).max(1.0), ..*space });
    place.sleeve.y += strip;
    place.words.at.y += strip;
    place
}

fn area(r: Rect) -> Area {
    Area { x: r.x, y: r.y, w: r.w, h: r.h }
}

impl PhlowRoot {
    /// The sleeves that go over everything but the sheets in this frame.
    pub(in crate::root) fn flying_sleeves(&mut self) -> Vec<AnyElement> {
        std::mem::take(&mut self.scene.flying)
    }

    fn scene_now(&self) -> Option<&'static Scene> {
        self.immersive().then(|| scene_of(self.listening_style())).flatten()
    }

    /// The scene that is open, or the one that is still going.
    fn scene_shown(&self) -> Option<&'static Scene> {
        self.scene_now().or_else(|| self.scene.style.filter(|_| self.scene_leaves()).and_then(scene_of))
    }

    /// Whether a scene is open.
    pub(in crate::root) fn scene_on(&self) -> bool {
        self.scene_now().is_some()
    }

    /// Whether its picture fills the window, so that nothing else has to be painted under it.
    pub(in crate::root) fn scene_covers(&self) -> bool {
        let now = Instant::now();
        self.scene_on() && self.scene.ready() && self.scene.come.at(now) >= 1.0 && self.scene.way() >= 1.0
    }

    /// Whether its frames also move the playhead on. Those that draw the picture alone do not,
    /// so then the playbar keeps its own timer.
    pub(in crate::root) fn scene_animating(&self) -> bool {
        self.tick.is_none() && self.scene_on() && self.sounding && self.scene.frames.asked()
    }

    pub(in crate::root) fn clear_scene(&mut self) {
        let old = std::mem::take(&mut self.scene);
        if !old.songs.sent.is_empty() {
            self.library.send(LibraryCmd::LoadWhole(Vec::new()));
        }
        for whole in old.songs.covers.into_iter().filter_map(|copy| copy.whole) {
            self.drop_whole(whole);
        }
        for sleeve in old.sleeves {
            self.drop_sleeve(sleeve);
        }
    }

    /// Its picture goes, unless the covers still have it and see to that themselves.
    fn drop_sleeve(&mut self, sleeve: Sleeve) {
        if let Some(whole) = sleeve.whole {
            self.drop_whole(whole);
        }
        let Some(image) = sleeve.image else { return };
        let kept = sleeve.cover.and_then(|key| self.covers.source(key));
        if !kept.is_some_and(|kept| Arc::ptr_eq(&kept, &image)) {
            self.graveyard.push(image);
        }
    }

    /// The feed was stirred at rest, or the state of the picture has changed.
    fn scene_says(&mut self, cx: &mut Context<Self>) {
        if let Some(on) = &mut self.scene.on
            && let State::Failed(text) = on.live.state()
        {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if on.said.as_ref() != Some(&text) {
                eprintln!("scene: failed {text}");
                #[cfg(test)]
                {
                    self.scene.seen.reports += 1;
                }
                on.said = Some(text);
            }
        }
        cx.notify();
    }

    /// Where the sleeve and the words of a scene stand. The playbar's coming and going moves
    /// neither.
    fn scene_place(&self, scene: &Scene, f: &Frame, scale: f32, ratio: f32) -> Place {
        let bar = self.scene_bar(f);
        let mut place = under(DRAG_HEIGHT, scene, &Space { size: [f.w, f.h], bar, ratio });
        let snap = |v: f32| (v * scale).round() / scale;
        let s = place.sleeve;
        let (x, y) = (snap(s.x), snap(s.y));
        place.sleeve = Rect { x, y, w: snap(s.x + s.w) - x, h: snap(s.y + s.h) - y };
        place
    }

    /// The top of the playbar.
    fn scene_bar(&self, f: &Frame) -> f32 {
        self.bar_place(f).map_or(f.player_top, |p| p.top).max(1.0)
    }

    /// Device pixels of the longer side of the sleeve.
    pub(super) fn scene_side(&self, f: &Frame, scale: f32) -> Option<f32> {
        let ratio = self.scene.sleeves.last().map_or(1.0, |s| s.ratio);
        let sleeve = self.scene_place(self.scene_now()?, f, scale, ratio).sleeve;
        Some((sleeve.w.max(sleeve.h) * scale).max(512.0))
    }

    /// The song and its sleeve, before the covers for this frame are painted.
    pub(super) fn advance_scene(&mut self, now: Instant, cx: &mut Context<Self>) {
        let Some(scene) = self.scene_now() else { return };
        if self.player.key().is_none() {
            return self.clear_scene();
        }
        self.scene.style = Some(self.listening_style());
        let Some((shown, _)) = self.scene_songs(now, cx) else { return };
        let plain = shown.song.cover.missing;
        let ratio = shown.song.cover.ratio;
        let still = self.still();
        let sleeves = &mut self.scene.sleeves;
        if sleeves.last().is_none_or(|s| (s.cover, s.plain) != (shown.cover, plain)) {
            let first = sleeves.is_empty();
            let mut come = Ease::at_rest(if first { 1.0 } else { 0.0 });
            // Without a fade it is whole in this very frame.
            come.go(1.0, scene.fade, !still && !scene.fade.is_zero(), now);
            #[cfg(test)]
            {
                self.scene.seen.came_over += usize::from(!first && come.at(now) < 1.0);
            }
            let (whole, open) = (shown.whole.clone(), Ease::at_rest(1.0));
            self.scene.sleeves.push(Sleeve { cover: shown.cover, plain, tone: shown.tone, ratio, image: None, whole, open, come });
        } else if let Some(sleeve) = sleeves.last_mut() {
            // A larger copy of the same cover is a little more exact.
            sleeve.ratio = ratio;
            if sleeve.whole.is_none() && shown.whole.is_some() {
                sleeve.whole = shown.whole.clone();
                sleeve.open = Ease::at_rest(0.0);
                sleeve.open.go(1.0, OPENS, !still, now);
            }
        }
        // Under a sleeve that is there in full nothing is left to see.
        let sleeves = &mut self.scene.sleeves;
        let whole = sleeves.iter().rposition(|s| s.come.at(now) >= 1.0).unwrap_or(0);
        let gone: Vec<_> = sleeves.drain(..whole.max(sleeves.len().saturating_sub(SLEEVES))).collect();
        // The lowest one left has nothing but the ground under it.
        if let Some(first) = self.scene.sleeves.first_mut().filter(|_| !gone.is_empty()) {
            first.come = Ease::at_rest(1.0);
        }
        for sleeve in gone {
            self.drop_sleeve(sleeve);
        }
    }

    /// The covers of its sleeves are among those painted in this frame.
    pub(in crate::root) fn paint_sleeves(&mut self) {
        for sleeve in self.scene.sleeves.iter_mut().filter(|s| !s.plain) {
            if let Some(face) = sleeve.cover.and_then(|key| self.covers.paint(key, false).face) {
                sleeve.image = Some(face);
            }
        }
    }

    /// The sheet that is open over it, if any.
    fn scene_sheet(&self, f: &Frame) -> Option<Rect> {
        let sheet = if self.browse.queue_open {
            self.sheet_rect(f)
        } else if self.browse.help_open {
            self.help_place(f).panel
        } else {
            return None;
        };
        Some(Rect { x: sheet.x, y: sheet.y, w: sheet.w, h: sheet.h })
    }

    /// Where the listener is in the song that is shown. That one's clock runs on while the player
    /// is at another song already.
    fn scene_clock(&mut self, shown: u64, now: Instant) -> Clock {
        let old = self.scene.clock.filter(|(of, _)| *of == shown).map(|(_, clock)| clock);
        let heard = self.player.heard(now).filter(|_| self.player.key().is_some_and(|key| key.0 == shown));
        let new = heard.map(|position| Clock { position, at: now, playing: self.sounding });
        let clock = match (old, new) {
            (Some(old), Some(new)) => old.follow(new),
            (Some(clock), None) | (None, Some(clock)) => clock,
            (None, None) => Clock { position: 0.0, at: now, playing: false },
        };
        self.scene.clock = Some((shown, clock));
        clock
    }

    pub(super) fn scene_elements(
        &mut self,
        f: &Frame,
        scale: f32,
        tokens: &Tokens,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (Some(scene), Some(shown)) = (self.scene_shown(), self.scene.songs.shown.clone()) else { return Vec::new() };
        let way = self.scene.way();
        let flight = self.scene.flight;
        // With little motion the sleeve stays where it is and comes with the rest.
        let shows = if flight.is_some_and(|flight| !flight.moves) { way } else { 1.0 };
        let flown = flight.filter(Flight::flies).map(|flight| flight.sleeve());
        let still = self.still();
        let place = self.scene_place(scene, f, scale, shown.song.cover.ratio);
        let sheet = self.scene_sheet(f);
        let words = self.scene_words(&place, sheet, &shown, still, window, now);
        let inputs = self.scene_inputs(scene, f, scale, &place, sheet, &shown, words, still, window, now, cx);

        match &self.scene.on {
            Some(on) => _ = on.feed.set(inputs),
            None if self.scene.songs.begun => self.scene.on = Some(On::new(scene, inputs, self.scene_run.notes.as_ref(), cx)),
            None => {}
        }
        // Painted at no strength it is built all the same.
        let ready = self.scene.ready();
        self.scene.come.go(if ready { 1.0 } else { 0.0 }, COME, ready && !still, now);
        let strength = self.scene.come.at(now) * way;

        let mut out = Vec::new();
        if let Some(on) = &self.scene.on {
            let marker = on.marker.clone();
            let picture = layer(move |window, b| {
                let _ = window.paint_image(b, b, Corners::default(), marker, 0, false);
            });
            out.push(div().absolute().size_full().opacity(strength).child(picture).into_any_element());
        }
        let mut flying = Vec::new();
        for (i, sleeve) in self.scene.sleeves.iter().enumerate() {
            let place = || (area(self.scene_place(scene, f, scale, sleeve.shape(now)).sleeve), CORNER);
            let (at, corner) = flown.unwrap_or_else(place);
            // One of another shape goes while the next one comes. Under one of the same it stays.
            let over = self.scene.sleeves.get(i + 1).filter(|next| next.ratio != sleeve.ratio);
            let much = sleeve.come.at(now) * over.map_or(1.0, |next| 1.0 - next.come.at(now));
            let missing = sleeve.cover.is_none_or(|key| self.covers.is_missing(key));
            #[cfg(test)]
            {
                let at = flown.map(|(at, _)| at);
                if self.scene.seen.on_its_way.is_none() && at.is_some() {
                    self.scene.seen.set_out = at;
                }
                self.scene.seen.on_its_way = at;
            }
            // Straight lines would stand out beside the round corners that it has at home.
            let edge = if !scene.edge { 0.0 } else if flown.is_some() { way } else { 1.0 };
            let sleeve = sleeve_element(sleeve, at, corner, missing, edge, flown.is_some(), much * shows);
            if flown.is_some() { flying.push(sleeve) } else { out.push(sleeve) }
        }
        self.scene.flying = flying;

        let ink = if strength >= WHITE { gpui::white() } else { hsla(tokens.text_primary) };
        let inks = [1.0, place.words.artist, ALBUM].map(|much| ink.opacity(much));
        let spoken = if place.words.resting { self.scene.spoken(still, now) } else { 1.0 };
        let lines: Vec<_> = self.scene.lines.shown(now).map(|(ink, much)| (ink.clone(), much * spoken)).collect();
        #[cfg(test)]
        {
            let bar = self.listening_awake(now);
            let s = &mut self.scene;
            s.seen.top = s.sleeves.last().map(|sleeve| (sleeve.image.is_some(), sleeve.come.at(now)));
            s.seen.ink = Some(ink);
            s.seen.frame(strength, bar, place.sleeve, &lines);
        }
        out.extend(lines.iter().filter(|(_, much)| *much > 0.0).map(|(ink, much)| ink.element(inks, *much * way)));
        out.extend(self.scene_surface(scene, f, place.sleeve, &shown, cx));
        self.scene_tick(now, window, cx);
        out
    }

    /// Sets the words, and says where those are that show or are coming.
    fn scene_words(
        &mut self,
        place: &Place,
        sheet: Option<Rect>,
        shown: &Shown,
        still: bool,
        window: &Window,
        now: Instant,
    ) -> Rect {
        let words = place.words;
        let at = match sheet {
            Some(sheet) => words::beside(words.at, words.centred, sheet),
            None => Some(words.at),
        };
        let ink = at.and_then(|at| Ink::set(&phlow_scenes::Words { at, ..words }, shown, &self.theme, window));
        let swap = if still { Duration::ZERO } else { words.swap };
        // One that goes takes its words along.
        let away = if self.scene_leaves() { self.scene.alone.is_some() } else { self.listening_awake(now) <= 0.0 };
        self.scene.alone = away.then(|| self.scene.alone.unwrap_or(now));
        self.scene.lines.change(ink, (shown.song.key, sheet.is_some()), swap, now);
        if words.resting && !away { Rect::default() } else { self.scene.lines.at() }
    }

    #[allow(clippy::too_many_arguments)]
    fn scene_inputs(
        &mut self,
        scene: &Scene,
        f: &Frame,
        scale: f32,
        place: &Place,
        sheet: Option<Rect>,
        shown: &Shown,
        words: Rect,
        still: bool,
        window: &Window,
        now: Instant,
        cx: &Context<Self>,
    ) -> Inputs {
        let window_now = (f.w, f.h, scale);
        if self.scene.paced != window_now {
            (self.scene.pace, self.scene.paced, self.scene.last) = (Pace::default(), window_now, None);
        }
        let step = self.scene.pace.step();
        let clock = self.scene_clock(shown.song.key, now);
        Inputs {
            song: shown.song.clone(),
            next: self.scene.songs.next.clone(),
            clock,
            layout: Layout {
                size: [f.w, f.h],
                scale,
                sleeve: place.sleeve,
                words,
                bar: self.scene_bar(f),
                awake: !self.immersive.rests(),
                still: still || step.still,
                flat: self.is_flat(),
                covered: sheet.is_some_and(|s| s.w * s.h >= COVERED * f.w * f.h),
                there: self.scene.flight.filter(Flight::flies).map_or(1.0, |flight| flight.way().powi(2).min(0.99)),
            },
            hand: self.scene.hand,
            press: self.scene.press,
            every: self.scene_every(scene, step.times, window, cx),
            quality: step.quality,
        }
    }

    /// What hears the pointer: the sleeve, and the scene from the header to the playbar.
    fn scene_surface(&self, scene: &'static Scene, f: &Frame, sleeve: Rect, shown: &Shown, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.listening_interactive() {
            return Vec::new();
        }
        // On its way it is nothing to press.
        let landed = !self.scene.flight.is_some_and(|flight| flight.flies());
        let button = scene.button && landed;
        let at = |id: &'static str, r: Rect| div().id(id).absolute().left(px(r.x)).top(px(r.y)).w(px(r.w)).h(px(r.h));
        let top = f.header_top() + f.header_button();
        let ground = at("scene", Rect { x: 0.0, y: top, w: f.w, h: (self.scene_bar(f) - top).max(0.0) })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    let (x, y) = (e.position.x.into(), e.position.y.into());
                    if !this.scene_on() || !this.listening_interactive() || button && area(sleeve).contains(x, y) {
                        return;
                    }
                    this.hints.pointer_down();
                    this.scene.press = Some(Touch { at: [x, y], when: Instant::now() });
                    window.prevent_default();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                let at: [f32; 2] = [e.position.x.into(), e.position.y.into()];
                let moved = this.scene.hand.is_none_or(|hand| hand.at != at);
                if scene.hand && moved && this.scene_on() && this.listening_interactive() {
                    this.scene.hand = Some(Touch { at, when: Instant::now() });
                    // A frame that is to come takes it along, unless it is for the picture alone.
                    if this.tick.is_some() || !this.scene.frames.asked() {
                        cx.notify();
                    }
                }
            }));
        if !landed {
            return vec![ground.into_any_element()];
        }
        let key = self.player.key();
        let song = [&shown.title, &shown.artist, &shown.album].map(|s| s.as_ref());
        let named = format!("{} — {} · {}", song[0], song[1], song[2]);
        let art = at("scene-art", sleeve).accessibility_id("scene-art");
        let art = if scene.button {
            let action = if self.sounding { "Pause" } else { "Play" };
            art.role(Role::Button)
                .aria_label(SharedString::from(format!("{action} {named}")))
                .cursor(CursorStyle::PointingHand)
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if this.scene_on() && this.listening_interactive() && this.player.key() == key {
                        this.transport(Transport::Toggle, cx);
                    }
                }))
        } else {
            art.role(Role::Image).aria_label(SharedString::from(named))
        };
        vec![ground.into_any_element(), art.into_any_element()]
    }

    /// Whether something that the app itself paints is on its way.
    fn scene_fades(&self, now: Instant) -> bool {
        let s = &self.scene;
        let speaks = !self.still() && s.alone.is_some_and(|since| now < since + SPEAK);
        s.come.moving(now) || s.sleeves.iter().any(|sleeve| sleeve.come.moving(now) || sleeve.open.moving(now)) || s.lines.moving(now) || speaks
    }

    /// A frame that is due for the picture. It draws the window without rendering the app, and
    /// says false where the app's own content has changed, so that it has to be rendered.
    pub(super) fn scene_beat(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let Some(tick) = self.tick.as_ref().and_then(WeakEntity::upgrade) else { return false };
        let (Some(scene), Some((song, _))) = (self.scene_now(), self.scene.clock) else { return false };
        let now = Instant::now();
        // A screen reader is told of what was rendered only.
        if window.is_a11y_active() || self.scene.flight.is_some() || self.scene.fading || self.scene_fades(now) {
            return false;
        }
        let Some(on) = &self.scene.on else { return false };
        let inputs = on.feed.get();
        // What the scene was told last has to hold still.
        let step = self.scene.pace.step();
        if self.scene_clock(song, now) != inputs.clock || self.scene_every(scene, step.times, window, cx) != inputs.every {
            return false;
        }
        self.scene_tick(now, window, cx);
        if self.scene.pace.step() != step {
            return false;
        }
        tick.update(cx, |_, cx| cx.notify());
        true
    }

    /// The time from one picture to the next. The way in and out is the app's own motion, which a
    /// battery does not slow down.
    fn scene_every(&self, scene: &Scene, times: u32, window: &Window, cx: &App) -> Duration {
        let on_battery = self.scene.flight.is_none() && (self.on_battery)();
        allowed(window.refresh_interval(cx), scene.above_100, times, on_battery, cx)
    }

    /// Asks for the next frame, as long as the picture or something on it moves. Once a frame of
    /// a scene, and nothing else belongs in here.
    fn scene_tick(&mut self, now: Instant, window: &Window, cx: &mut Context<Self>) {
        let Some(scene) = self.scene_now() else { return };
        let fades = self.scene_fades(now);
        let s = &mut self.scene;
        // Before there is a picture the sleeve and the words may move all the same.
        let feed = s.on.as_ref().map(|on| on.feed.clone()).filter(|_| s.ready() && window.is_visible());
        let feed = feed.map(|feed| (feed.get(), feed)).filter(|(inputs, _)| !inputs.layout.covered);

        // With little motion a song that plays moves nothing, and is looked at now and then.
        if let Some((_, feed)) = feed.as_ref().filter(|(inputs, _)| inputs.layout.still && inputs.clock.playing) {
            if s.renew.as_ref().is_none_or(|(at, _)| now >= *at) {
                if s.renew.is_some() {
                    feed.stir();
                }
                s.renew = Some((now + RENEW, wake_at(now + RENEW, cx)));
            }
        } else {
            s.renew = None;
        }

        let moves = feed.is_some_and(|(_, feed)| feed.busy());
        s.fading = fades;
        if !window.is_visible() || !moves && !fades {
            s.frames.stop();
            s.last = None;
            return;
        }
        if let Some((last, asked)) = s.last.filter(|_| moves) {
            s.pace.frame(asked, now.saturating_duration_since(last));
        }
        let times = s.pace.step().times;
        let next = self.scene_every(scene, times, window, cx);
        self.scene.last = moves.then_some((now, next));
        Frames::ask(self, |root| &mut root.scene.frames, next, now, window, cx);
    }
}

/// Paints as much of a padded sprite as fits the shape of `bounds`, from its middle.
fn paint_middle(window: &mut Window, bounds: Bounds<Pixels>, corners: Corners<Pixels>, image: &Arc<RenderImage>) {
    let s = image.size(0);
    let [w, h] = [s.width.0, s.height.0].map(|side| (side - 2).max(1) as f32);
    let one = (bounds.size.width / w).max(bounds.size.height / h);
    let all = size(one * (w + 2.0), one * (h + 2.0));
    let origin = point(bounds.left() + (bounds.size.width - all.width) / 2.0, bounds.top() + (bounds.size.height - all.height) / 2.0);
    paint_bitmap(window, bounds, Bounds { origin, size: all }, corners, image);
}

fn sleeve_element(sleeve: &Sleeve, at: Area, corner: f32, missing: bool, edge: f32, flies: bool, opacity: f32) -> AnyElement {
    let (image, whole, tone) = (sleeve.image.clone(), sleeve.whole.clone(), sleeve.tone);
    let disc = (sleeve.plain && missing).then_some([190, 197, 200]);
    let paint = layer(move |window, b| {
        match (&whole, &image) {
            (Some(whole), _) => paint_middle(window, b, Corners::all(px(corner)), whole),
            // On its way a square may have to fill another shape.
            (None, Some(image)) if flies => paint_middle(window, b, Corners::all(px(corner)), image),
            (None, Some(image)) => paint_sprite(window, b, Corners::all(px(corner)), image),
            (None, None) => paint_flat(window, b, corner, at.w / 256.0, tone, disc),
        }
        if edge > 0.0 {
            let line = size(b.size.width, px(1.0));
            window.paint_quad(fill(Bounds { origin: b.origin, size: line }, gpui::white().opacity(EDGES.0 * edge)));
            let foot = point(b.left(), b.bottom() - px(1.0));
            window.paint_quad(fill(Bounds { origin: foot, size: line }, gpui::black().opacity(EDGES.1 * edge)));
        }
    });
    let at = div().absolute().left(px(at.x)).top(px(at.y)).w(px(at.w)).h(px(at.h));
    at.opacity(opacity).child(paint).into_any_element()
}

/// What the tests of the window look at.
#[cfg(test)]
pub(in crate::root) mod inside {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::words::Part;
    use super::*;

    thread_local! {
        /// The scene of every view that has one.
        pub static SCENE: Cell<Option<&'static Scene>> = const { Cell::new(None) };
        /// What kind of card the host takes the test's to be. The tests draw on whatever there
        /// is, a software renderer too.
        pub static KIND: Cell<wgpu::DeviceType> = const { Cell::new(wgpu::DeviceType::Other) };
    }

    pub fn under_a_strip(high: f32, scene: &Scene, space: &Space) -> Place {
        under(high, scene, space)
    }

    /// The last frame.
    #[derive(Default)]
    pub struct Seen {
        pub frames: usize,
        pub strength: f32,
        pub sleeve: Rect,
        /// Where the uppermost sleeve is, while it comes or goes.
        pub on_its_way: Option<Area>,
        /// Where it was in the first frame of its last way. A slow machine is further on by the
        /// time that a test looks.
        pub set_out: Option<Area>,
        lines: Vec<(Rc<Ink>, f32)>,
        /// Whether the uppermost sleeve has its picture, and how strong it is.
        pub top: Option<(bool, f32)>,
        pub ink: Option<gpui::Hsla>,
        /// How often a sleeve began to come over another. On a slow machine the fade may have
        /// ended by the time that a test looks.
        pub came_over: usize,
        /// How often a failure was told.
        pub reports: usize,
        /// The playbar and the words were on screen in one frame, ever.
        pub both: bool,
    }

    impl Seen {
        pub(super) fn frame(&mut self, strength: f32, bar: f32, sleeve: Rect, lines: &[(Rc<Ink>, f32)]) {
            self.frames += 1;
            (self.strength, self.sleeve, self.lines) = (strength, sleeve, lines.to_vec());
            self.both |= bar > 0.0 && lines.iter().any(|(_, much)| *much > 0.0);
        }

        /// The titles on screen, where the words of each stand, and how strong they are.
        pub fn words(&self) -> Vec<(String, Rect, f32)> {
            let shown = self.lines.iter().filter(|(_, much)| *much > 0.0);
            shown.map(|(ink, much)| (ink.says(Part::Title).join("/"), ink.at, *much)).collect()
        }
    }

    impl SceneView {
        /// How much the pace has taken away.
        pub fn slowed(&self) -> phlow_scenes::Step {
            self.pace.step()
        }

        pub fn seen(&self) -> &Seen {
            &self.seen
        }

        pub fn feed(&self) -> Option<&Arc<Feed>> {
            self.on.as_ref().map(|on| &on.feed)
        }

        pub fn image_id(&self) -> Option<usize> {
            self.on.as_ref().map(|on| on.live.image_id())
        }

        pub fn state(&self) -> Option<State> {
            self.on.as_ref().map(|on| on.live.state())
        }

        pub fn said(&self) -> Option<&str> {
            self.on.as_ref()?.said.as_deref()
        }

        pub fn asked(&self) -> bool {
            self.frames.asked()
        }

        /// Whether the next song's cover is read, so that it can come over at once.
        pub fn next_is_read(&self) -> bool {
            self.songs.next.is_some()
        }

        pub fn sleeves(&self) -> usize {
            self.sleeves.len()
        }

        /// How strong the lowest sleeve is.
        pub fn lowest(&self) -> f32 {
            self.sleeves.first().map_or(1.0, |sleeve| sleeve.come.at(Instant::now()))
        }

        /// The shape of the uppermost one.
        pub fn shape(&self) -> Option<f32> {
            self.sleeves.last().map(|sleeve| sleeve.ratio)
        }

        /// The whole covers that are waited for.
        pub fn asked_whole(&self) -> Vec<CoverKey> {
            self.songs.sent.clone()
        }

        /// The shape that the uppermost sleeve shows, in its place.
        pub fn opened(&self) -> Option<f32> {
            self.sleeves.last().map(|sleeve| sleeve.shape(Instant::now()))
        }

        /// The whole cover on the uppermost sleeve.
        pub fn whole(&self) -> Option<&Arc<RenderImage>> {
            self.sleeves.last()?.whole.as_ref()
        }

        pub fn covers(&self) -> usize {
            self.songs.covers.len()
        }

        pub fn title(&self) -> Option<&str> {
            self.songs.shown.as_ref().map(|shown| shown.title.as_ref())
        }

        /// Nothing of a scene is left.
        pub fn empty(&self) -> bool {
            self.on.is_none() && self.songs.shown.is_none() && self.songs.covers.is_empty() && self.sleeves.is_empty()
        }
    }
}

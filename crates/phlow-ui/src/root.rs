//! The window's root view: event delivery, the shared room light, glass
//! panels, the header and the mount points later tasks fill.
//!
//! Nothing here polls. The bridge thread wakes one retained task, which drains
//! the inbox in bounded batches. Bakes run on the background executor and land
//! with a notify. Animation frames are requested only while the covers move or
//! the room or the theme is visibly fading; an idle window renders nothing.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::Instant;

use futures::StreamExt;
use gpui::{
    AppContext, Context, FocusHandle, Hsla, InteractiveElement, IntoElement,
    ParentElement, Render, RenderImage, Role, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Task, Window, actions, div, point, px,
};
use image::RgbaImage;
use phlow_audio::{AudioCmd, AudioEvent, AudioHandle};
use phlow_library::{CoverKey, LibraryCmd, LibraryEvent, LibraryHandle, Snapshot, TrackId};
use phlow_theme::{Rgba as TRgba, Theme, Tokens};

use crate::art::{room_shade, to_render};
use crate::bridge::{BATCH, Bridge, Inbox, UiEvent, spawn_bridge};
use crate::fade::TokenFade;
use crate::flat;
use crate::glass::{
    Field, RoomSample, band_max, dimmed, hsla, pad_edges, room_layers,
};
use crate::header::{Control, HeaderLayout};
use crate::import::{ImportStatus, ImportView};
use crate::light::{Dimmer, RoomKey, RoomLight};
use crate::shell::{BenchSettings, MotionPref, SharedSnapshot, UiInputs, reduced_motion};
use crate::stack::{CoverStack, CoverStream, Sprite};
use crate::filing::Filing;
use crate::songs::COLUMNS;
use crate::state::{Browse, View};
use crate::text_input::{TextInput, TextInputStyle};
use crate::tooltip::HintClock;

mod albums;
mod artists;
mod board;
mod caption;
mod controls;
mod covers;
mod discography;
mod experiments;
mod finish;
mod header_button;
mod help;
mod hints;
mod import;
mod inlay;
mod keys;
mod listening;
mod navigation;
mod overlays;
mod paced;
mod place;
mod player;
mod poses;
mod probe;
mod queue;
mod ruler;
mod search;
mod settings;
mod songs;
mod stack;
mod sleeve_shadow;
mod status;
#[cfg(test)]
mod tests;
mod thumbs;
mod tour;
mod typing;
mod views;
mod wall;

pub(crate) use paced::Paced;

use hints::{CAPTION_TIPS, Tip};
use overlays::{Overlays, RESIZE_SETTLE};
use player::Part;

pub(crate) use crate::experiments::Experiment;

actions!(phlow, [FocusNext, FocusPrev]);

/// Size of the static shade bake (stretched to the window).
const SHADE_SIZE: (u32, u32) = (320, 200);
/// Face of a record without art.
const MISSING_ART: [u8; 3] = [0x35, 0x43, 0x4B];
/// Field colour behind art without a palette.
const DEFAULT_ROOM_BG: [u8; 3] = [0x64, 0x72, 0x7A];

#[derive(Clone)]
enum RoomField {
    /// Resolved to the current theme's base colour when painted.
    Flat,
    /// The field as a sprite, as pixels for the stack's edges, and its row maxima.
    Baked { image: Arc<RenderImage>, shaded: Option<Arc<RenderImage>>, pixels: Arc<RgbaImage>, profile: Arc<[[u8; 3]]> },
}

/// A baked field in the atlas, or on its way there.
struct RoomImage {
    key: RoomKey,
    image: Arc<RenderImage>,
    /// Whether a frame has shown it, and so uploaded it.
    painted: bool,
    shaded: Option<Arc<RenderImage>>,
    shaded_painted: bool,
}

pub struct PhlowRoot {
    library: LibraryHandle,
    audio: AudioHandle,
    inbox: Arc<Mutex<Inbox>>,
    bridge: Option<Bridge>,
    _pump: Task<()>,
    shared: SharedSnapshot,
    snap: Arc<Snapshot>,
    /// The pictures of the artists there are by now.
    photos: Arc<phlow_library::ArtistPhotos>,
    browse: Browse,
    import: ImportStatus,
    /// What the import experiment knows of the scans, and its ink.
    scans: import::Scans,
    roots: Vec<PathBuf>,

    /// As the finish shows it.
    theme: Arc<Theme>,
    theme_rev: u64,
    finishing: finish::Finishing,
    /// In a pose, a theme that has just come, and whether any of it was seen.
    recoloured: Option<bool>,
    fade: TokenFade,
    motion: MotionPref,
    /// What the desktop says about reduced motion.
    portal: Option<bool>,
    /// See [`UiInputs::on_battery`].
    on_battery: fn() -> bool,

    room: RoomLight<RoomField>,
    dimmer: Dimmer,
    /// Every baked room image still held, so pruned ones leave the atlas.
    room_images: Vec<RoomImage>,
    room_timer: Option<Task<()>>,
    shade: Option<Arc<RenderImage>>,
    shade_pixels: Option<Arc<RgbaImage>>,

    stack: CoverStack,
    stack_timer: Option<Task<()>>,
    rail_focus: FocusHandle,
    covers: CoverStream<Arc<RenderImage>>,
    spot: Option<stack::Spot>,
    sleeve_shadow: sleeve_shadow::ShadowCache,
    edge_cache: Option<stack::EdgeCache>,
    /// The song in the player, whose thumbnail is kept at hand.
    playing: Option<TrackId>,
    /// Whether that song is running rather than paused.
    sounding: bool,
    caption: caption::Caption,
    album_facts: albums::AlbumFacts,
    inlay: inlay::Inlay,
    names: artists::Names,
    songs: songs::SongList,
    wall: wall::Wall,
    ruler: ruler::Ruler,
    player: player::Player,
    place: place::Place,
    navigation: navigation::Navigation,
    queue: queue::Queue,
    search: search::Search,
    help: help::Help,
    /// Which new behaviours are on; see `experiment`.
    experiments: experiments::Trials,
    /// The names in the listening view.
    words: listening::Words,
    /// The other listening view, of the experiment.
    immersive: listening::Immersive,
    overtones: listening::Overtones,
    line_by_line: listening::LineByLine,
    scene: listening::SceneView,
    scene_run: listening::SceneRun,
    settings: settings::Settings,
    thumbs: thumbs::Thumbs,

    overlays: Overlays,
    #[cfg(target_os = "macos")]
    window_buttons_visible: bool,
    last_size: (f32, f32),
    resized_at: Option<Instant>,
    resize_timer: Option<Task<()>>,
    graveyard: Vec<Arc<RenderImage>>,
    /// Bytes of lights, glass and room fields the next frame paints for the
    /// first time. They come out of the covers' upload budget.
    first_paints: usize,

    focus: FocusHandle,
    /// Every control that takes focus by itself.
    controls: Vec<(Tip, FocusHandle)>,
    hints: HintClock<Tip>,
    /// The control or song under the pointer.
    hovered: Option<Tip>,
    keys: controls::OneKey,
    hint_timer: Option<Task<()>>,
    toasts: status::Toasts,
    _subs: Vec<Subscription>,

    pose: Option<String>,
    pose_sent: Option<(u32, u32)>,
    probe: probe::Probe,
    stage: probe::Stage,
    /// For the poses of the listening view: the cover it shows large, since
    /// when, and how many pixels wide it is there by now.
    large: Option<(CoverKey, Instant, i32)>,
    typing: typing::Typing,
    /// What was in the deck before its pose.
    posed_key: Option<phlow_audio::QueueKey>,
    /// Told of a new picture of a scene in place of this view. `None` where the window is this
    /// view and nothing else, as in most tests.
    tick: Option<gpui::WeakEntity<paced::Tick>>,
    /// The `hint` poses: this control takes focus as if by Tab, showing its
    /// ring and hint.
    posed: Option<Tip>,
    /// The `focus` poses: the stack, or a list, has the focus as if by Tab, and
    /// shows its ring.
    rail_pose: bool,
    /// The `tour` poses, and whether Tab is on its way through this one.
    tour: bool,
    touring: bool,
    _bench: Option<BenchSettings>,
    started: Instant,
    first_paint: bool,
    shut: bool,
    at_quit: Option<Box<dyn FnOnce()>>,
    /// Counts what was asked to play; see `intend`.
    intent: Cell<u64>,
    /// While a queue is being lined up: what is to be added to it, or taken out.
    changes: RefCell<Option<Vec<AudioCmd>>>,
    /// Every command for the engine, in order.
    #[cfg(test)]
    sent: RefCell<Vec<AudioCmd>>,
    /// What the library was asked for about its folders and photos, in order.
    #[cfg(test)]
    told: RefCell<Vec<String>>,
}

/// Yields once to the executor so a long drain never holds the UI thread.
struct YieldNow(bool);

impl Future for YieldNow {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> Poll<()> {
        if self.0 {
            Poll::Ready(())
        } else {
            self.0 = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }
}

fn rgb8(c: TRgba) -> [u8; 3] {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [q(c.r), q(c.g), q(c.b)]
}

/// `a` of what marks on a surface are made with: white, or the ink in flat.
fn white(a: f32) -> Hsla {
    flat::ink(a)
}

fn hex(rgb: u32, a: f32) -> Hsla {
    let c = |s: u32| ((rgb >> s) & 0xFF) as f32 / 255.0;
    gpui::Rgba { r: c(16), g: c(8), b: c(0), a }.into()
}

/// A shadow blurred by a Gaussian of `sigma`, which is half of a CSS blur radius.
fn shadow(color: Hsla, y: f32, sigma: f32, spread: f32, inset: bool) -> gpui::BoxShadow {
    gpui::BoxShadow { color, offset: point(px(0.0), px(y)), blur_radius: px(sigma), spread_radius: px(spread), inset }
}

impl PhlowRoot {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, inputs: UiInputs) -> Self {
        let UiInputs {
            library,
            library_events,
            audio,
            audio_events,
            settings,
            shared,
            viewport: _,
            roots,
            theme,
            motion,
            portal,
            media,
            on_battery,
            volume,
            save_volume,
            browse: remembered,
            save_browse,
            experiments: tried,
            save_experiments,
            finish,
            save_finish,
            at_quit,
            started,
            pose,
            bench,
        } = inputs;
        let now = Instant::now();
        let finishing = finish::Finishing::new(finish, save_finish, theme.clone());
        let theme = finish::dressed(&theme, finish);
        let inbox = Arc::new(Mutex::new(Inbox::new()));
        let (wake_tx, mut wake_rx) = futures::channel::mpsc::channel::<()>(1);
        let (heard, themes) = (settings.heard.clone(), settings.themes.clone());
        let bridge = spawn_bridge(library_events, audio_events, themes, heard, portal, media, inbox.clone(), wake_tx);
        let pump = cx.spawn(async move |this, cx| {
            while wake_rx.next().await.is_some() {
                loop {
                    let Ok(more) = this.update(cx, |this, cx| this.drain(cx)) else { return };
                    if !more {
                        break;
                    }
                    YieldNow(false).await;
                }
            }
        });

        // The static light of the room and the spotlight, baked once.
        let lights = cx.background_executor().spawn(async move {
            let shade = room_shade(SHADE_SIZE.0, SHADE_SIZE.1);
            (to_render(pad_edges(&shade)), Arc::new(shade), stack::bake_spot())
        });
        cx.spawn(async move |this, cx| {
            let (image, pixels, spot) = lights.await;
            let _ = this.update(cx, |this, cx| {
                this.first_paints += [&image, &spot.0, &spot.1].iter().map(|i| i.bytes()).sum::<usize>();
                this.shade = Some(image);
                this.shade_pixels = Some(pixels);
                this.spot = Some(spot);
                cx.notify();
            });
        })
        .detach();

        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut subs = Vec::new();
        // Tab order: the header, the covers, the caption, the songs, the index, the deck.
        let after_header = Control::ALL.len() as isize + 1;
        let stop = |cx: &mut Context<Self>, at: isize| cx.focus_handle().tab_index(at).tab_stop(true);
        let mut controls: Vec<(Tip, FocusHandle)> =
            Control::ALL.iter().map(|&c| (Tip::Header(c), stop(cx, c.tab_index()))).collect();
        controls.extend(CAPTION_TIPS.iter().enumerate().map(|(i, &tip)| (tip, stop(cx, after_header + 1 + i as isize))));
        // The facts come right after the last of them, which is painted before.
        controls.extend(Filing::ALL.map(|by| (Tip::Fact(by), stop(cx, after_header + CAPTION_TIPS.len() as isize))));
        // The headers of the Songs table stand before its songs.
        controls.extend(COLUMNS.iter().map(|&c| (Tip::Sort(c), stop(cx, after_header))));
        // The credit of a photo comes after the names that it is among.
        controls.push((Tip::Credit, stop(cx, after_header + 1)));
        // So does the wall over it.
        controls.extend(wall::WallPart::ALL.map(|part| (Tip::Wall(part), stop(cx, after_header))));
        let after_songs = after_header + 2 + CAPTION_TIPS.len() as isize;
        controls.push((Tip::Strip, stop(cx, after_songs)));
        // The letters come between.
        controls.extend(Part::ALL.iter().enumerate().map(|(i, &part)| {
            (Tip::Deck(part), stop(cx, after_songs + 2 + i as isize).tab_stop(part.tab_stop()))
        }));
        // The panel of the experiments leaves the rest at hand, so it comes last.
        let after_deck = after_songs + 2 + Part::ALL.len() as isize;
        controls.extend(experiments::Trial::all().enumerate().map(|(i, t)| (Tip::Trial(t), stop(cx, after_deck + i as isize))));
        // These come and go with the sheets and search.
        controls.extend([Tip::UndoQueue, Tip::CloseQueue, Tip::CloseSearch, Tip::CloseHelp].map(|tip| (tip, stop(cx, 1))));
        for (tip, h) in &controls {
            let tip = *tip;
            subs.push(cx.on_focus(h, window, move |this, window, cx| {
                if tip == Tip::CloseHelp && this.help.arrived() {
                    return redraw(window, cx);
                }
                let keyboard = this.by_keyboard(window);
                this.hints.focus(tip, keyboard, Instant::now());
                this.schedule_hint(cx);
                redraw(window, cx);
            }));
            subs.push(cx.on_blur(h, window, move |this, window, cx| {
                // Pressing the strip or a rail takes the keyboard off it, not its hint.
                if !this.ruler.scrubbing() && !this.player.held() {
                    this.hints.blur(tip);
                }
                redraw(window, cx);
            }));
        }
        let rail_focus = stop(cx, after_header);
        subs.push(cx.on_focus(&rail_focus, window, |_, window, cx| redraw(window, cx)));
        subs.push(cx.on_blur(&rail_focus, window, |_, window, cx| redraw(window, cx)));
        // The names and the songs of the table stand where the covers do.
        let [names_focus, songs_focus] = [after_header, after_header + 1].map(|at| stop(cx, at));
        for h in [&names_focus, &songs_focus] {
            subs.push(cx.on_focus(h, window, |_, window, cx| redraw(window, cx)));
            subs.push(cx.on_blur(h, window, |_, window, cx| redraw(window, cx)));
        }
        let list_focus = stop(cx, after_header + 1 + CAPTION_TIPS.len() as isize);
        subs.push(cx.on_focus(&list_focus, window, |this, window, cx| {
            this.enter_inlay();
            if let Some(i) = this.browse.song_focus {
                let keyboard = this.by_keyboard(window);
                this.hints.focus(Tip::Song(i), keyboard, Instant::now());
            }
            redraw(window, cx);
        }));
        let list = list_focus.clone();
        subs.push(cx.on_blur(&list_focus, window, move |this, window, cx| {
            // An inactive window blurs too; the place in the list stays.
            if !list.is_focused(window) {
                this.leave_inlay();
            }
            if let Some(tip @ Tip::Song(_)) = this.hints.visible(Instant::now()) {
                this.hints.blur(tip);
            }
            redraw(window, cx);
        }));
        let letters_focus = stop(cx, after_songs + 1);
        subs.push(cx.on_focus(&letters_focus, window, |this, window, cx| {
            this.enter_letters();
            if !this.by_keyboard(window) {
                this.hints.pointer_down();
            }
            redraw(window, cx);
        }));
        subs.push(cx.on_blur(&letters_focus, window, |this, window, cx| {
            if let Some(letter) = this.ruler.walked.take() {
                this.hints.blur(Tip::Letter(letter));
            }
            redraw(window, cx);
        }));
        // The queue of the listening view stands where the covers do.
        let queue_focus = stop(cx, after_header);
        subs.push(cx.on_focus(&queue_focus, window, |this, window, cx| {
            this.enter_queue();
            redraw(window, cx);
        }));
        subs.push(cx.on_blur(&queue_focus, window, |this, window, cx| {
            this.queue.left();
            if let Some(tip @ Tip::Queued(_)) = this.hints.visible(Instant::now()) {
                this.hints.blur(tip);
            }
            redraw(window, cx);
        }));
        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.let_go_keys(cx);
                this.cancel_stack(cx);
                this.let_go_ruler(cx);
                this.let_go_deck(cx);
                this.let_go_songs(cx);
            } else {
                this.look_at_settings();
            }
        }));
        subs.push(cx.observe_window_visibility(window, |this, v, window, cx| {
            this.deck_seen(v.is_visible(), cx);
            if !v.is_visible() {
                this.hide_lines(window);
            }
        }));
        subs.push(cx.on_app_quit(|this, _| {
            this.shutdown();
            async {}
        }));

        let snap = shared.read().map(|s| s.clone()).unwrap_or_else(|p| p.into_inner().clone());
        let (browse, generation) = (Browse::restored(&snap, remembered), snap.generation);
        let style = TextInputStyle::search(&theme, true);
        let field = cx.new(|cx| TextInput::new("Search", style, window, cx));
        subs.push(cx.subscribe_in(&field, window, Self::on_search_field));
        let reduced = !theme.motion.enabled || reduced_motion(motion, None);
        let tour = pose.as_deref().and_then(tour::posed).map(str::to_owned);
        let (pose, tour) = (tour.clone().or(pose), tour.is_some());
        if let Some(p) = &pose
            && !matches!(p.as_str(), "rest" | "focus" | "fling" | "scrub" | "long-title" | "first" | "last" | "experiments")
            && hints::posed(p).is_none()
            && poses::posed(p).is_none()
            && poses::posed_over(p).is_none()
            && poses::posed_search(p).is_none()
            && settings::posed(p).is_none()
            && probe::playback(p).is_none()
        {
            eprintln!("phlow: unknown pose {p:?}; showing the rest state");
        }
        let posed = pose.as_deref().and_then(hints::posed);
        let rail_pose = pose.as_deref().is_some_and(|p| {
            p == "focus"
                || poses::posed(p).is_some_and(|(_, part)| part == poses::Part::Focus)
                || poses::posed_over(p).is_some_and(|(_, part)| part == poses::OverPart::Focus)
        });
        if rail_pose {
            window.focus(&rail_focus, cx);
        }
        let close_help = controls.iter().find(|(tip, _)| *tip == Tip::CloseHelp).expect("it was just made").1.clone();
        let mut this = Self {
            library,
            audio,
            inbox,
            bridge: Some(bridge),
            _pump: pump,
            shared,
            snap,
            photos: Default::default(),
            browse,
            import: ImportStatus::default(),
            scans: import::Scans::new(cx),
            roots,
            fade: TokenFade::steady(theme.tokens, now),
            theme,
            theme_rev: 0,
            finishing,
            recoloured: None,
            motion,
            portal: None,
            on_battery,
            room: RoomLight::new(reduced),
            dimmer: Dimmer::default(),
            room_images: Vec::new(),
            room_timer: None,
            shade: None,
            shade_pixels: None,
            stack: CoverStack::default(),
            stack_timer: None,
            rail_focus,
            covers: CoverStream::default(),
            spot: None,
            sleeve_shadow: Default::default(),
            edge_cache: None,
            playing: None,
            sounding: false,
            caption: caption::Caption::default(),
            album_facts: albums::AlbumFacts::default(),
            inlay: inlay::Inlay::new(list_focus),
            names: artists::Names::new(names_focus),
            songs: songs::SongList::new(songs_focus),
            wall: wall::Wall::default(),
            ruler: ruler::Ruler::new(letters_focus),
            player: player::Player::new(!window.is_visible(), volume, save_volume),
            place: place::Place::new(remembered, save_browse),
            navigation: navigation::Navigation::default(),
            queue: queue::Queue::new(queue_focus),
            search: search::Search::new(field, generation, window, cx),
            help: help::Help::new(close_help),
            experiments: experiments::Trials::new(tried, save_experiments),
            words: listening::Words::default(),
            immersive: listening::Immersive::new(stop(cx, after_header)),
            overtones: Default::default(),
            line_by_line: Default::default(),
            scene: Default::default(),
            scene_run: Default::default(),
            tick: None,
            settings: settings::Settings::new(settings, pose.as_deref(), cx),
            thumbs: thumbs::Thumbs::default(),
            overlays: Overlays::default(),
            #[cfg(target_os = "macos")]
            window_buttons_visible: true,
            last_size: (0.0, 0.0),
            resized_at: None,
            resize_timer: None,
            graveyard: Vec::new(),
            first_paints: 0,
            focus,
            controls,
            hints: HintClock::new(),
            hovered: None,
            keys: controls::OneKey::default(),
            hint_timer: None,
            toasts: status::Toasts::default(),
            _subs: subs,
            pose,
            pose_sent: None,
            probe: probe::Probe::default(),
            stage: probe::Stage::default(),
            large: None,
            typing: typing::Typing::default(),
            posed_key: None,
            posed,
            rail_pose,
            tour,
            touring: false,
            _bench: bench,
            started,
            first_paint: false,
            shut: false,
            at_quit,
            intent: Cell::new(0),
            changes: RefCell::new(None),
            #[cfg(test)]
            sent: Default::default(),
            #[cfg(test)]
            told: Default::default(),
        };
        this.fetch_photos();
        this.send_audio(AudioCmd::SetVolume(this.player.volume.level()));
        if this.player.volume.muted() {
            this.send_audio(AudioCmd::SetMuted(true));
        }
        // A list that opens has the keyboard, as if a key had led to it.
        if this.settings.open || matches!(this.browse.view(), View::Artists | View::Songs) {
            window.focus(&this.surface().clone(), cx);
        }
        this.start_experiments(window, cx);
        this
    }

    /// Stops the engines and the bridge. Safe to call more than once.
    fn shutdown(&mut self) {
        if self.shut {
            return;
        }
        self.shut = true;
        self.player.save_volume();
        self.save_place();
        self.library.send(LibraryCmd::Shutdown);
        self.audio.send(AudioCmd::Shutdown);
        self.bridge.take();
        self.room_timer.take();
        self.stack_timer.take();
        self.hint_timer.take();
        self.toasts = status::Toasts::default();
        self.resize_timer.take();
        self.clear_scene();
        if let Some(finish) = self.at_quit.take() {
            finish();
        }
    }

    // ------------------------------------------------------------ delivery

    /// Handles one bounded batch. Returns whether more is waiting.
    fn drain(&mut self, cx: &mut Context<Self>) -> bool {
        let batch = self.inbox.lock().unwrap_or_else(|p| p.into_inner()).take(BATCH);
        let now = Instant::now();
        let mut visible = false;
        for e in batch {
            // The settings say how a scan goes.
            visible |= e.redraws(self.snap.albums.is_empty() || self.settings.open);
            // `pose-ready` is printed by the frame after the scan.
            visible |= self.pose.is_some() && matches!(e, UiEvent::Library(LibraryEvent::ScanFinished(_)));
            match e {
                UiEvent::Library(e) => self.on_library(e, now, cx),
                UiEvent::Audio(e) => self.on_audio(e, now, cx),
                UiEvent::Theme(Ok(theme)) => {
                    self.theme_came();
                    self.set_theme(theme, now);
                    // A room can have its tinge from the theme.
                    self.update_room(now, cx);
                }
                UiEvent::Theme(Err(e)) => self.theme_failed(&e, cx),
                UiEvent::ReducedMotion(says) => {
                    self.portal = says;
                    self.motion_changed(now);
                }
                UiEvent::Media(cmd) => self.on_media(&cmd, cx),
                UiEvent::Settings(e) => self.on_settings(e, cx),
            }
        }
        if visible {
            cx.notify();
        }
        !self.inbox.lock().unwrap_or_else(|p| p.into_inner()).is_empty()
    }

    fn on_library(&mut self, e: LibraryEvent, now: Instant, cx: &mut Context<Self>) {
        self.hear_library(&e, now, cx);
        match e {
            LibraryEvent::Snapshot(s) => self.set_snapshot(s, now, cx),
            LibraryEvent::ScanProgress(p) => self.import.progress(p),
            LibraryEvent::ScanFinished(r) => {
                if self.pose.is_some() {
                    println!("scanned: {} added, {} updated, {} gone, {} as before", r.added, r.updated, r.missing, r.unchanged);
                }
                self.import.finished(r);
            }
            LibraryEvent::SearchResults { stamp, hits, order } => self.search_answered(stamp, &hits, order, cx),
            LibraryEvent::Cover { key, size, image } => self.cover_arrived(key, size, image, cx),
            LibraryEvent::CoverFailed { key, size } => self.cover_failed(key, size, cx),
            LibraryEvent::Whole { key, image } => self.whole_arrived(key, image, cx),
            LibraryEvent::ArtistPhotos(photos) => {
                self.photos = photos;
                self.names.records.photos_changed();
            }
            LibraryEvent::Error(message) => {
                if !phlow_library::is_warning(&message) {
                    self.import.failed(&message);
                }
                self.show_toast(message, cx);
            }
        }
    }

    fn on_audio(&mut self, e: AudioEvent, now: Instant, cx: &mut Context<Self>) {
        match e {
            AudioEvent::Status(s) => self.on_status(s, now, cx),
            AudioEvent::Queue { items, cursor } => self.on_queue(items, cursor, cx),
            AudioEvent::TrackStarted { key, .. } => self.on_started(key, cx),
            AudioEvent::Seeked { key, position_ms } => self.on_seeked(key, position_ms, cx),
            AudioEvent::Error { key, message } => {
                eprintln!("phlow: {message}");
                self.on_fault(key, &message, cx);
            }
        }
    }

    /// Everything the engine is asked for goes through here.
    fn send_audio(&self, cmd: AudioCmd) {
        use AudioCmd::{Append, Insert, Move, Remove, Seek, SetUpcoming, SeekTo, SetMuted, SetVolume, Shutdown};
        match cmd {
            // About the queue, not about what plays.
            Append(_) | Remove(_) | Insert { .. } | Move { .. } | SetUpcoming(_) => {
                self.remember_edit(&cmd);
                if let Some(changes) = &mut *self.changes.borrow_mut() {
                    changes.push(cmd);
                    return;
                }
            }
            Seek(_) | SeekTo { .. } | SetVolume(_) | SetMuted(_) | Shutdown => {}
            _ => self.intend(),
        }
        self.tell_engine(cmd);
    }

    /// The same for what the library is asked about its folders and photos.
    fn tell_library(&self, cmd: LibraryCmd) {
        #[cfg(test)]
        self.told.borrow_mut().push(format!("{cmd:?}"));
        self.library.send(cmd);
    }

    fn tell_engine(&self, cmd: AudioCmd) {
        #[cfg(test)]
        self.sent.borrow_mut().push(cmd.clone());
        self.audio.send(cmd);
    }

    /// Something new is to be played, or not to be. A queue that is still being
    /// lined up for what was asked before is out of date from here on, and what
    /// was to change in it changes in the one there is.
    fn intend(&self) {
        self.intent.set(self.intent.get() + 1);
        let changes = self.changes.take();
        changes.into_iter().flatten().for_each(|cmd| self.tell_engine(cmd));
    }

    /// A long queue is about to be lined up on a worker. Returns the intent it
    /// is for: it counts as long as there is no newer one.
    fn line_up(&self) -> u64 {
        self.intend();
        self.changes.replace(Some(Vec::new()));
        self.intent.get()
    }

    /// The queue is there: it plays, and then changes as was asked meanwhile.
    fn lined_up(&self, replace: AudioCmd) {
        let changes = self.changes.take();
        self.tell_engine(replace);
        changes.into_iter().flatten().for_each(|cmd| self.tell_engine(cmd));
    }

    fn set_snapshot(&mut self, s: Arc<Snapshot>, now: Instant, cx: &mut Context<Self>) {
        // What the covers did since the last frame counts in the old order, and
        // from here on the stack's slots must be those of the new one.
        self.follow_stack();
        let old_shared = {
            let mut g = self.shared.write().unwrap_or_else(|p| p.into_inner());
            std::mem::replace(&mut *g, s.clone())
        };
        let old = std::mem::replace(&mut self.snap, s);
        let opened = self.browse.adopt(&old, &self.snap);
        self.search_adopts(&old, cx);
        self.navigation_adopts(&old);
        self.learn_song(self.player.key());
        self.prune_measurements(&old);
        self.sync_stack(now);
        self.keep_names(&old);
        if opened && *self.browse.view() == View::Artists {
            self.enter_names(false);
        }
        self.sort_songs(cx);
        // Large snapshots are freed off the UI thread.
        cx.background_executor()
            .spawn(async move {
                drop(old);
                drop(old_shared);
            })
            .detach();
        self.room.allow_retries();
        self.covers.allow_retries();
        self.retry_wall();

        let mut next = 0u64;
        if let Some(cue) = self.browse.initial_queue(&self.snap, &mut next) {
            self.send_queue(cue);
        }
        self.update_room(now, cx);
    }

    /// Sends a new queue, or more of it, with occurrence keys from the engine's own sequence.
    fn send_queue(&self, mut cmd: AudioCmd) {
        if let AudioCmd::Replace { items, .. } | AudioCmd::Append(items) | AudioCmd::Insert { items, .. } = &mut cmd {
            for item in items {
                item.key = self.audio.keys().next();
            }
        }
        self.send_audio(cmd);
    }

    fn set_theme(&mut self, theme: Arc<Theme>, now: Instant) {
        self.dress(theme);
        self.fade = TokenFade::new(self.fade.at(now), self.theme.tokens, now, self.still());
        self.motion_changed(now);
        if self.pose.is_some() {
            println!("theme: heard at {}", probe::unix_ms());
            self.recoloured = Some(false);
        }
    }

    /// How much is to move may have changed. Once it is little, whatever is
    /// under way ends here: otherwise it would go on to its end, and what waits
    /// for a frame would still move when there is motion again.
    fn motion_changed(&mut self, now: Instant) {
        let still = self.still();
        self.room.set_reduced_motion(still);
        if !still {
            return;
        }
        self.fade = TokenFade::steady(self.theme.tokens, now);
        for list in [
            &mut self.inlay.scroll,
            &mut self.names.scroll,
            &mut self.songs.scroll,
            &mut self.queue.scroll,
            &mut self.search.scroll,
            &mut self.help.scroll,
        ] {
            list.arrive();
        }
        self.inlay.rise = None;
        self.search.arrive(now);
        self.player.arrive();
        self.end_flight();
        // The covers fade there instead, in the next frame.
    }

    /// Whether what moves by itself only fades, or is there at once: the theme
    /// has no motion, or the user, or their desktop, asks for little of it.
    fn still(&self) -> bool {
        !self.theme.motion.enabled || reduced_motion(self.motion, self.portal)
    }

    // ------------------------------------------------------------ room

    /// One cancellable timer for when a ready selection becomes eligible.
    fn schedule_room(&mut self, cx: &mut Context<Self>) {
        self.room_timer = self.room.next_wake().map(|at| wake_at(at, cx));
    }

    fn field(&self, f: &RoomField, tokens: &Tokens, combined: bool) -> Field {
        match f {
            RoomField::Flat => Field::Flat(hsla(self.bare_room(tokens))),
            RoomField::Baked { shaded: Some(image), .. } if combined => Field::Baked(image.clone()),
            RoomField::Baked { image, .. } => Field::Baked(image.clone()),
        }
    }

    // ------------------------------------------------------------ glass

    /// The brightest colour behind a panel that spans `band` of the window's
    /// height, in each field that this frame paints. In flat there is nothing
    /// behind anything.
    fn behind(&self, room: &RoomSample, held: &[RoomField], band: (f32, f32), tokens: &Tokens) -> Vec<[u8; 3]> {
        if self.is_flat() {
            return Vec::new();
        }
        if held.is_empty() {
            return vec![rgb8(tokens.room_substrate)];
        }
        let bright = |field: &RoomField| match field {
            RoomField::Flat => rgb8(self.bare_room(tokens)),
            RoomField::Baked { profile, .. } => band_max(profile, band.0, band.1),
        };
        held.iter().map(|field| dimmed(bright(field), room.strength, tokens.room_substrate)).collect()
    }

    // ------------------------------------------------------------ header

    /// Whether focus shows its ring: it came by a key, or a pose stands for one.
    fn by_keyboard(&self, window: &Window) -> bool {
        window.last_input_was_keyboard() || self.posed.is_some() || self.rail_pose || self.touring
    }

    /// Whether Back stands in the header: there is a view to go back to.
    fn shows_back(&self) -> bool {
        self.browse.active_scope().is_some() && !self.settings.open
    }

    /// The focus handle of `tip`.
    fn handle(&self, tip: Tip) -> FocusHandle {
        self.controls.iter().find(|(k, _)| *k == tip).map(|(_, h)| h.clone()).expect("every control has a focus handle")
    }

    /// Gives the keyboard back to the covers, or the names, when what had it is
    /// not in this frame: Back, a title that is no longer cut, the index, or
    /// another view's list.
    fn keep_focus(&mut self, hl: &HeaderLayout, caption: bool, window: &Window, cx: &mut Context<Self>) {
        let page = self.settings.open;
        let index = self.shown_index() && !page;
        let (title, artist) = self.caption.cut();
        let gone = |tip: &Tip| match tip {
            Tip::Header(c) => hl.controls.iter().all(|(k, _)| k != c),
            Tip::Sort(_) | Tip::Wall(_) | Tip::Strip if page => true,
            Tip::Title => !(caption && title),
            Tip::ArtistLine => !(caption && artist),
            Tip::Artist | Tip::Append => !caption,
            Tip::Fact(by) => !self.album_facts.shows(*by),
            Tip::Deck(part) => self.deck_lost(*part),
            Tip::Strip => !self.shown_strip(),
            Tip::Credit => !self.shows_credit(),
            Tip::Sort(column) => self.head_cell(*column).is_none(),
            Tip::Wall(part) => !self.shows_wall(*part),
            Tip::CloseQueue => !self.browse.queue_open,
            Tip::UndoQueue => !self.shows_undo(),
            Tip::CloseSearch => !self.searching(),
            Tip::CloseHelp => !self.browse.help_open,
            Tip::Trial(trial) => !self.shows_trial(*trial),
            _ => !index,
        };
        let lost = self.controls.iter().find(|(tip, h)| h.is_focused(window) && gone(tip)).map(|(tip, _)| *tip);
        if let Some(tip) = lost {
            self.hints.forget(|t| t == tip);
        }
        let surface = self.surface();
        let left = [&self.rail_focus, &self.names.focus, &self.songs.focus].into_iter().any(|h| h != surface && h.is_focused(window))
            || if page { self.inlay.focus.is_focused(window) || self.focus.is_focused(window) } else { self.settings.has_keyboard(window) };
        let closed = self.queue_place().is_none() && self.queue.focus.is_focused(window);
        if left || closed || lost.is_some() || (!index && self.ruler.focus.is_focused(window)) {
            let surface = surface.clone();
            window.defer(cx, move |window, cx| window.focus(&surface, cx));
        }
    }
}

/// Asks for a frame from a focus listener. GPUI calls those while it draws, and
/// forgets a notify made then.
fn redraw(window: &mut Window, cx: &mut Context<PhlowRoot>) {
    cx.defer_in(window, |_, _, cx| cx.notify());
}

/// A one-shot timer that re-renders the view at `at`. Dropping the task cancels it.
fn wake_at(at: Instant, cx: &mut Context<PhlowRoot>) -> Task<()> {
    let delay = at.saturating_duration_since(Instant::now());
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(delay).await;
        let _ = this.update(cx, |_, cx| cx.notify());
    })
}

impl Drop for PhlowRoot {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Render for PhlowRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        self.probe_begin();
        for image in self.graveyard.drain(..) {
            window.drop_image(image).ok();
        }
        self.tidy_lines();
        let vs = window.viewport_size();
        let (w, h): (f32, f32) = (vs.width.into(), vs.height.into());
        let resized = (w, h) != self.last_size;
        if resized {
            if self.last_size != (0.0, 0.0) {
                self.resized_at = Some(now);
                self.resize_timer = Some(wake_at(now + RESIZE_SETTLE, cx));
            }
            self.last_size = (w, h);
        }
        let scale = window.scale_factor();
        let f = self.file_frame(self.frame_now(w, h));
        let (surfaces, recolouring) = self.surfaces(now);
        flat::begin(self.is_flat().then_some(&surfaces));
        let tokens = surfaces.page;
        self.probe_theme(now, window, cx);
        let theme = self.theme.clone();

        // The stack moves first: everything after reads the one pose it leaves.
        let mut travelling = self.advance_stack(&f, scale, now, cx);
        travelling |= self.advance_inlay(&f, window, now, cx);
        self.advance_navigation(window, now, cx);
        travelling |= self.advance_names(&f, scale, now);
        travelling |= self.advance_songs(&f, now);
        travelling |= self.advance_queue(&f, now);
        travelling |= self.advance_search(&f, now, cx);
        travelling |= self.advance_help(&f, now);
        travelling |= self.advance_immersive(&f, scale, window, now, cx);
        #[cfg(target_os = "macos")]
        {
            // AppKit owns the buttons. Hide them only once the deck has
            // faded out, and restore them on wake or leaving Listening.
            let visible = !self.immersive() || !self.immersive.rests() || self.listening_awake(now) > 0.0;
            if self.window_buttons_visible != visible {
                window.set_native_titlebar_visibility(visible);
                self.window_buttons_visible = visible;
            }
        }
        travelling |= self.advance_keys(&f, now, window, cx);
        travelling |= self.experiments_appear(now);
        self.watch_place(cx);
        self.graveyard.extend(self.thumbs.begin_frame());
        self.feed_room(cx);
        self.request_covers(&f, scale);
        self.sort_scans();

        // One immutable room sample for every surface this frame.
        self.dimmer.aim(self.room_strength() * self.ink_light(), !self.still(), now);
        let strength = self.dimmer.at(now);
        let sample = self.room.sample(now);
        let fading = sample.as_ref().is_some_and(|s| s.mix < 1.0 && s.from_key != s.to_key);
        // Compositing a fixed shade commutes with the crossfade when
        // both ends are opaque. Dimmed rooms need their original substrate.
        let ready = |f: &RoomField| matches!(f, RoomField::Baked { shaded: Some(_), .. });
        let combined = strength == 1.0 && !self.is_flat()
            && sample.as_ref().is_some_and(|s| ready(&s.to) && (!fading || ready(&s.from)));
        let room = RoomSample {
            from: sample.as_ref().map(|s| self.field(&s.from, &tokens, combined)),
            to: sample.as_ref().map(|s| self.field(&s.to, &tokens, combined)),
            mix: sample.as_ref().map_or(1.0, |s| s.mix),
            fading,
            strength,
            shade: self.shade.clone().filter(|_| !combined && !self.is_flat()),
            substrate: hsla(tokens.room_substrate),
            window: (w, h),
            solid: None,
        };
        let [sheets, decks] = [&surfaces.sheet, &surfaces.deck].map(|t| RoomSample {
            solid: self.is_flat().then(|| hsla(t.surface_base)),
            ..room.clone()
        });
        let held: Vec<RoomField> = match &sample {
            Some(s) if fading => vec![s.from.clone(), s.to.clone()],
            Some(s) => vec![s.to.clone()],
            None => vec![],
        };
        for field in &held {
            if let RoomField::Baked { image, .. } = field
                && let Some(i) = self.room_images.iter_mut().find(|i| Arc::ptr_eq(&i.image, image))
            {
                let (painted, sprite) = match &i.shaded {
                    Some(baked) if combined => (&mut i.shaded_painted, baked),
                    _ => (&mut i.painted, image),
                };
                if !std::mem::replace(painted, true) {
                    self.first_paints += sprite.bytes();
                }
            }
        }
        let room = &room;
        let (from, to) = (sample.as_ref().map(|s| &s.from), sample.as_ref().map(|s| &s.to));
        let grounds = (if fading { from } else { to }, to, room.mix);
        let scene = stack::Scene { f: &f, scale, tokens: &tokens, room: grounds, strength, now };
        let covers = self.stack_elements(&scene, window, cx);
        self.probe_large(now);
        // Pruned fields leave the sprite atlas.
        let (keep, gone): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.room_images).into_iter().partition(|i| self.room.is_pinned(i.key));
        self.room_images = keep;
        for retired in gone {
            self.graveyard.push(retired.image);
            self.graveyard.extend(retired.shaded);
        }

        let sweeping = self.snap.albums.is_empty()
            && self.import.view() == ImportView::Walking
            && !self.experiment(Experiment::Import)
            && !self.still();
        let moving = travelling
            || self.covers.deferred()
            || self.room.needs_frame(now)
            || self.dimmer.moving(now)
            || self.fade.active(now)
            || recolouring
            || self.player.swelling(now)
            || self.inking(now)
            || sweeping;
        if moving {
            window.request_animation_frame();
        }

        let back = self.shows_back();
        let mut hl = self.header_plan(&f, back);
        self.label_header(&hl, &f, scale, window);
        let listening = self.listening();
        if listening {
            hl.controls.clear();
        }
        let header = self.header_elements(&f, &mut hl, scale, room, &held, &tokens, now, window, cx);
        // The settings stand in place of the view, which comes back as it was.
        let page = self.settings_page(&f, room, &held, &tokens, window, cx);
        let (mut caption, mut songs, mut names, mut table, mut index) = Default::default();
        if page.is_none() {
            caption = self.caption_elements(&f, scale, room, &held, &tokens, now, window, cx);
            songs = self.inlay_elements(&f, scale, &tokens, window, cx);
            names = self.names_elements(&f, scale, &tokens, window, cx);
            table = self.songs_elements(&f, scale, room, &held, &tokens, window, cx);
            index = self.ruler_elements(&f, scale, &tokens, window, cx);
        }
        let stage = self.stage_elements(&f, scale, room, &held, &tokens, now, window, cx);
        let deck = self.render_player(&f, scale, &decks, &held, &surfaces.deck, moving, now, window, cx);
        let sheet = self.queue_sheet(&f, scale, &decks, &held, &surfaces.deck, now, window, cx);
        let search = self.search_elements(&f, scale, &sheets, &held, &surfaces.sheet, now, window, cx);
        let help = self.help_sheet(&f, scale, &sheets, &held, &surfaces.sheet, now, window, cx);
        let board = self.board_element(&f, scale, &sheets, &held, &surfaces.sheet, now, window, cx);
        let trials = self.experiments_panel(&f, scale, &sheets, &held, &surfaces.sheet, now, window, cx);
        let deck = self.deck_at_rest(deck, now);
        let rest = self.rest_cover(cx);
        let import = self.import_elements(&f, scale, &sheets, &held, &surfaces.sheet, now, window, cx);
        let shield = self.search_shield(cx);
        self.keep_focus(&hl, !caption.is_empty(), window, cx);
        let overlays_exact = self.settle_overlays();

        let hint = self.hints.visible(now).filter(|_| !self.help.keys.revealed(now));
        let hint = hint.and_then(|tip| self.hint_element(tip, &f, &hl, window));
        let keys = self.keys_layer(&f, &hl, now, window, cx);

        // Pose readiness: the opening room is steady and every bake has landed.
        let room_steady = self.snap.albums.is_empty() || self.room.steady(now);
        let hint_shown = self.posed.is_none() || self.hints.visible(now).is_some();
        if let Some(tip) = self.posed
            && !hint_shown
            && self.import.settled()
            && !moving
            && self.pose_album(now, window)
        {
            // The window may be inactive, and then focusing it says nothing.
            let (h, tip) = match tip {
                Tip::Song(_) => {
                    self.enter_inlay();
                    (self.inlay.focus.clone(), Tip::Song(self.browse.song_focus.unwrap_or(0)))
                }
                Tip::Letter(_) => {
                    self.enter_letters();
                    (self.ruler.focus.clone(), Tip::Letter(self.ruler.walked.unwrap_or(0)))
                }
                tip => (self.handle(tip), tip),
            };
            window.defer(cx, move |window, cx| window.focus(&h, cx));
            self.hints.focus(tip, true, now);
            window.request_animation_frame();
        }
        let ready = self.import.settled()
            && hint_shown
            && self.shade.is_some()
            && overlays_exact
            && room_steady
            && self.stack.at_rest()
            && self.covers.settled()
            && self.thumb_settled()
            && self.thumbs.settled()
            && self.wall_settled()
            && !moving
            && !self.resizing(now);
        let size = (w.round() as u32, h.round() as u32);
        if ready && self.pose.is_some() && self.pose_sent != Some(size) && self.pose_album(now, window)
            && self.pose_list(&f, window, cx)
            && self.stage_playback(&f, window, cx)
            && self.pose_over(window, cx)
            && self.pose_search(window, cx)
            && self.probe_ready(window, cx)
        {
            self.pose_sent = Some(size);
            let pose = format!("{}{}", if self.tour { "tour:" } else { "" }, self.pose.as_deref().unwrap_or_default());
            if self.tour && !self.touring {
                self.start_tour(window, cx);
            }
            cx.on_next_frame(window, move |_, _, _| {
                use std::io::Write;
                println!("phlow: pose-ready {pose} {}x{}", size.0, size.1);
                let _ = std::io::stdout().flush();
            });
        }
        // The pictures that went in this frame are let go of in the next one.
        if !moving && !self.graveyard.is_empty() {
            window.request_animation_frame();
        }
        let typed = self.typing_mark(now, window, cx);
        if !self.first_paint {
            self.first_paint = true;
            if self._bench.is_some() {
                eprintln!("phlow: first frame after {:?}", self.started.elapsed());
            }
        }

        div()
            .id("phlow")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &FocusNext, window, cx| this.tab(false, window, cx)))
            .on_action(cx.listener(|this, _: &FocusPrev, window, cx| this.tab(true, window, cx)))
            .on_key_down(cx.listener(Self::on_key))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_modifiers_changed(cx.listener(Self::on_modifiers))
            .role(Role::Application)
            .aria_label("Phlow")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(hsla(tokens.room_substrate))
            .font_family(SharedString::from(theme.fonts.body.clone()))
            .text_color(hsla(tokens.text_primary))
            .children(if self.is_flat() || self.scene_covers() { Vec::new() } else { room_layers(room, 0.0) })
            .children(self.nothing_to_draw().map(|surface| div().track_focus(surface)))
            .children(covers)
            .children(songs)
            .children(names)
            .children(table)
            .children(caption)
            .children(index)
            .children(page)
            .children(stage)
            // The system drags the window by its top and still sends the clicks there. They
            // are not for the artwork, but they wake it and put the search away.
            .children((crate::layout::DRAG_HEIGHT > 0.0 && listening).then(|| {
                let strip = div().id("window-drag").absolute().left(px(0.0)).top(px(0.0));
                strip.w_full().h(px(crate::layout::DRAG_HEIGHT)).occlude()
            }))
            .children(header.covered)
            .children(shield)
            .children(deck)
            .children(rest)
            .children(self.flying_sleeves())
            .children(self.status(&f, &tokens, now))
            .children(header.faces)
            .children(import)
            .children(search)
            .children(board)
            .children(sheet)
            .children(help)
            .children(trials)
            .child(
                div()
                    .id("mount-overlays")
                    .absolute()
                    .left(px(0.0))
                    .top(px(0.0))
                    .size_full()
                    .children(self.toast_element(&f, &tokens, now))
                    .children(hint)
                    .children(keys),
            )
            .children(self.probe_mark(now))
            .children(typed)
    }
}

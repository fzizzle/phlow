//! The settings page, between the header and the deck. What stands in
//! `config.toml` is sent to the keeper of that file and shows at once, and what
//! the keeper says afterwards counts. The finish, the listening artwork and the
//! experiments change the same way as by their keys.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use gpui::{
    AnyElement, AppContext, Bounds, Context, Div, FocusHandle, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, PathPromptOptions, Pixels, Role, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Subscription, Task, Toggled, Window, canvas, div, point, prelude::FluentBuilder, px,
};
use phlow_library::{LibraryCmd, PhotoSearch};
use phlow_theme::{Rgba, ThemeError, Tokens};

use super::experiments::toggle;
use super::header_button::inner_rings;
use super::queue::Back;
use super::{Experiment, PhlowRoot, RoomField, Tip, redraw, white};
use crate::experiments::ListeningStyle;
use crate::flat::{self, Finish};
use crate::glass::{HOVER_FILL, RoomSample, SCRIM, hsla, words_shade};
use crate::header::{Control, Rect};
use crate::icons::{Glyph, icon};
use crate::import::{outcome, tilde};
use crate::layout::Frame;
use crate::settings::{Change, FileState, Problem, SettingsCmd, SettingsEvent, SettingsInputs, Spot, ThemeChoice};
use crate::shell::MotionPref;
use crate::state::{Key, KeyPress};
use crate::style_picture::{picture, tiles, tiles_height};

/// How long a second chooser of folders waits for the first. One that never
/// answers must not keep the row for good.
const CHOOSER: Duration = Duration::from_secs(5);
/// Height of a row.
const ROW: f32 = 46.0;
/// Where the words of a row begin, behind its sign.
const INDENT: f32 = 36.0;
/// What the face of a row has beyond its words, on either side.
const ROOM: f32 = 12.0;
/// The width of the column, in a compact window and in a wide one.
const COLUMN: (f32, f32) = (544.0, 640.0);
/// Under this width of the window what can be done stands below its label.
const NARROW: f32 = 400.0;
/// From the edge of the header's buttons to the title, and from the last row to
/// the deck.
const CLEAR: (f32, f32) = (64.0, 12.0);
/// What cannot be used now.
const OFF: f32 = 0.5;

const MOTIONS: [(&str, MotionPref); 3] =
    [("System", MotionPref::System), ("Reduced", MotionPref::Reduced), ("Full", MotionPref::Full)];

/// What on the page takes the keyboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Stop {
    /// Opens and closes the list of the themes.
    Themes,
    Theme(String),
    Finish(Finish),
    Motion(MotionPref),
    Style(ListeningStyle),
    Photos,
    /// Asks whether this folder is to go.
    Remove(String),
    Keep,
    ReallyRemove,
    Add,
    Scan,
    Experiments,
    Shortcuts,
    OpenConfig,
    OpenConfigFolder,
    OpenThemes,
    /// The same file, where a mistake in it is said.
    Mend,
    Again(Spot),
}

/// A message at its place on the page.
struct Said {
    at: Spot,
    words: SharedString,
    again: Option<Change>,
}

pub(super) struct Settings {
    pub(super) open: bool,
    /// The file as the window takes it to be, with what it has asked for.
    pub(super) file: FileState,
    /// The folders of this run, from the command line.
    given: Option<Vec<PathBuf>>,
    config: PathBuf,
    themes_dir: PathBuf,
    ask: Sender<SettingsCmd>,
    /// The newest edit.
    asked: u64,
    /// What the library was told about photos from the web. Nothing in a pose.
    fetching: Option<bool>,
    /// Why the theme that should be on is not.
    theme_error: Option<SharedString>,
    /// Whether the list of the themes is open.
    listing: bool,
    said: Vec<Said>,
    /// The chooser was asked for just now.
    choosing: Option<Task<()>>,
    /// The folder that is about to go.
    removing: Option<String>,
    /// A folder that a pose shows as not there.
    away: Option<PathBuf>,
    /// A scan was asked for here, so its end is said here.
    scanned: bool,
    stops: Vec<(Stop, FocusHandle, [Subscription; 2])>,
    /// Which of them the last frame had, and in which row of the page.
    shown: Vec<(Stop, usize)>,
    /// The one that was last brought into sight.
    seen: Option<Stop>,
    pub(super) page: FocusHandle,
    pub(super) scroll: ScrollHandle,
    back: Option<Back>,
}

impl Settings {
    pub(super) fn new(inputs: SettingsInputs, pose: Option<&str>, cx: &mut Context<PhlowRoot>) -> Self {
        let SettingsInputs { file, given, config, themes_dir, ask, .. } = inputs;
        let at = Control::ALL.len() as isize + 1;
        let mut it = Self {
            open: false,
            file,
            given,
            config,
            themes_dir,
            ask,
            asked: 0,
            fetching: None,
            theme_error: None,
            listing: false,
            said: Vec::new(),
            choosing: None,
            removing: None,
            away: None,
            scanned: false,
            stops: Vec::new(),
            shown: Vec::new(),
            seen: None,
            page: cx.focus_handle().tab_index(at).tab_stop(false),
            scroll: ScrollHandle::new(),
            back: None,
        };
        if let Some(pose) = pose.and_then(posed) {
            it.strike(pose);
        }
        it
    }

    /// Whether what stands in the file cannot be changed: there is a mistake in it.
    fn locked(&self) -> bool {
        !self.file.problems.is_empty()
    }

    pub(super) fn focused(&self, window: &Window) -> Option<&Stop> {
        self.stops.iter().find(|(_, h, _)| h.is_focused(window)).map(|(stop, ..)| stop)
    }

    /// Whether the page, or anything on it, has the keyboard.
    pub(super) fn has_keyboard(&self, window: &Window) -> bool {
        self.page.is_focused(window) || self.focused(window).is_some()
    }

    /// What has the keyboard, and the row that it is in, for a tour of the page.
    pub(super) fn stop(&self, window: &Window) -> Option<(String, Rect)> {
        let on = self.focused(window)?;
        let row = self.shown.iter().find(|(stop, _)| stop == on)?.1;
        let b = self.scroll.bounds_for_item(row)?;
        let y = b.top() + self.scroll.offset().y;
        let at = Rect { x: b.left().into(), y: y.into(), w: b.size.width.into(), h: b.size.height.into() };
        Some((format!("{on:?}"), at))
    }

    /// Asks the keeper for `change`, which shows already.
    fn edit(&mut self, change: Change) {
        self.said.retain(|said| said.at != change.at());
        let seen = self.file.saved.clone();
        change.apply(&mut self.file.saved);
        self.asked += 1;
        let _ = self.ask.send(SettingsCmd::Edit { id: self.asked, seen, change });
    }

    fn say(&mut self, at: Spot, words: impl Into<SharedString>, again: Option<Change>) {
        self.said.retain(|said| said.at != at);
        self.said.push(Said { at, words: words.into(), again });
    }

    /// How strongly a row shows that the edge of the page cuts: the less of it
    /// is there, the less.
    fn fade(&self, row: usize) -> f32 {
        let Some(b) = self.scroll.bounds_for_item(row) else { return 1.0 };
        let (view, y) = (self.scroll.bounds(), self.scroll.offset().y);
        let over = (view.top() - (b.top() + y)).max(px(0.0));
        let under = (b.bottom() + y - view.bottom()).max(px(0.0));
        (1.0 - (over + under) / b.size.height.max(px(1.0))).clamp(0.0, 1.0)
    }

    #[cfg(test)]
    pub(super) fn config(&self) -> PathBuf {
        self.config.clone()
    }

    #[cfg(test)]
    pub(super) fn themes_dir(&self) -> PathBuf {
        self.themes_dir.clone()
    }

    #[cfg(test)]
    pub(super) fn messages(&self) -> Vec<(Spot, String)> {
        self.said.iter().map(|s| (s.at, s.words.to_string())).collect()
    }
}

impl PhlowRoot {
    // ------------------------------------------------------------ opening

    /// The gear, or its key: the page comes over the view, or goes. The queue
    /// that is open over either stays open.
    pub(super) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_help(window, cx);
        if self.settings.open {
            return self.close_settings(window, cx);
        }
        self.leave_search(window, cx);
        if self.listening() {
            let action = self.browse.toggle_listening();
            self.act(action, window, cx);
        }
        self.hush_finish();
        self.cancel_stack(cx);
        self.let_go_ruler(cx);
        self.let_go_songs(cx);
        self.leave_inlay();
        self.hints.pointer_down();
        self.hovered = self.hovered.filter(|tip| matches!(tip, Tip::Header(_) | Tip::Deck(_)));
        let back = if self.browse.queue_open { None } else { self.keep_back(window, cx) };
        let s = &mut self.settings;
        s.back = back;
        s.scroll.set_offset(Default::default());
        (s.open, s.seen) = (true, None);
        let _ = s.ask.send(SettingsCmd::Look);
        if s.locked() {
            // The page says it in full.
            self.hush();
        }
        if !self.browse.queue_open {
            let page = self.settings.page.clone();
            window.focus(&page, cx);
        }
        cx.notify();
    }

    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings.open {
            return;
        }
        self.hints.pointer_down();
        let back = self.settings.back.take();
        self.leave_settings();
        if !self.browse.queue_open {
            self.give_back(back, window, cx);
        }
        cx.notify();
    }

    /// The same where something else gets the keyboard.
    pub(super) fn leave_settings(&mut self) {
        let s = &mut self.settings;
        (s.open, s.listing, s.scanned) = (false, false, false);
        (s.removing, s.back) = (None, None);
        s.said.clear();
    }

    /// The window has come to the front: somebody may have been at the file.
    pub(super) fn look_at_settings(&self) {
        let _ = self.settings.ask.send(SettingsCmd::Look);
    }

    /// The finish has changed by its key: its row comes into sight, if it is not, with a
    /// little of what is beside it.
    pub(super) fn show_finish(&mut self, cx: &mut Context<Self>) {
        let s = &self.settings;
        let row = s.shown.iter().find(|(stop, _)| matches!(stop, Stop::Finish(_))).and_then(|(_, row)| s.scroll.bounds_for_item(*row));
        if let Some(row) = row {
            let (view, at) = (s.scroll.bounds(), s.scroll.offset());
            let (over, under) = (view.top() - (row.top() + at.y), row.bottom() + at.y - view.bottom());
            let by = if over > px(0.0) { over + px(ROW) } else if under > px(0.0) { -under - px(ROW) } else { px(0.0) };
            s.scroll.set_offset(point(at.x, (at.y + by).clamp(-s.scroll.max_offset().y, px(0.0))));
        }
        cx.notify();
    }

    // --------------------------------------------------------------- keys

    /// Whether `e` is the key for the settings, as the system has it.
    pub(super) fn opens_settings(&self, e: &KeyDownEvent) -> bool {
        let m = e.keystroke.modifiers;
        let held = if cfg!(target_os = "macos") { m.platform } else { m.control };
        e.keystroke.key == "," && held && m.number_of_modifiers() == 1
    }

    /// A key while the page is open. Returns whether that is all there is to it:
    /// what the view under it does with a key waits, and what plays keeps its own.
    pub(super) fn settings_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (key, shift) = (e.keystroke.key.as_str(), e.keystroke.modifiers.shift);
        let on = self.settings.focused(window).cloned();
        let control = self.controls.iter().find(|(_, h)| h.is_focused(window)).map(|(tip, _)| *tip);
        if let Some(on) = on.as_ref().filter(|_| !shift && matches!(key, "left" | "right" | "up" | "down"))
            && let Some(to) = self.beside(on, matches!(key, "right" | "down"))
        {
            if self.usable(&to) {
                self.press_setting(to.clone(), window, cx);
                let handle = self.setting_handle(to, window, cx);
                window.focus(&handle, cx);
            }
            return true;
        }
        match key {
            "left" | "right" if shift => return false,
            // A button takes these when they come up.
            "space" => return on.is_some() || control.is_some(),
            "left" | "right" | "up" | "down" | "home" | "end" | "pageup" | "pagedown"
                if matches!(control, Some(Tip::Deck(part)) if part.is_rail()) =>
            {
                return false;
            }
            "escape" if e.is_held => {}
            "escape" if self.settings.removing.is_some() => self.keep_folder(window, cx),
            "escape" if self.settings.listing => self.press_setting(Stop::Themes, window, cx),
            "escape" => self.close_settings(window, cx),
            "pagedown" | "pageup" | "up" | "down" | "home" | "end" => {
                let scroll = &self.settings.scroll;
                let mut offset = scroll.offset();
                let (page, all) = (scroll.bounds().size.height * 0.9, scroll.max_offset().y);
                offset.y += match key {
                    "pagedown" => -page,
                    "pageup" => page,
                    "down" => -px(ROW),
                    "up" => px(ROW),
                    "home" => all,
                    _ => -all,
                };
                offset.y = offset.y.clamp(-all, px(0.0));
                scroll.set_offset(offset);
                cx.notify();
            }
            name => {
                let typed = e.keystroke.key_char.as_deref().unwrap_or(name);
                return !matches!(typed, "1" | "2" | "3" | "/" | "?" | "q" | "Q" | "f" | "F" | "m" | "M");
            }
        }
        true
    }

    /// The next one of the set that `on` is one of.
    fn beside(&self, on: &Stop, forth: bool) -> Option<Stop> {
        let set: Vec<Stop> = match on {
            Stop::Finish(_) => Finish::ALL.map(Stop::Finish).into(),
            Stop::Motion(_) => MOTIONS.map(|(_, m)| Stop::Motion(m)).into(),
            Stop::Style(_) => ListeningStyle::ALL.map(Stop::Style).into(),
            Stop::Theme(_) => self.settings.file.themes.iter().map(|t| Stop::Theme(t.name.clone())).collect(),
            _ => return None,
        };
        let i = set.iter().position(|s| s == on)?;
        Some(set[(i + if forth { 1 } else { set.len() - 1 }) % set.len()].clone())
    }

    /// Whether it can be changed now: what stands in a file with a mistake cannot.
    fn usable(&self, stop: &Stop) -> bool {
        let in_file = matches!(
            stop,
            Stop::Theme(_) | Stop::Motion(_) | Stop::Photos | Stop::Remove(_) | Stop::ReallyRemove | Stop::Add | Stop::Again(_)
        );
        !(in_file && self.settings.locked())
            && match stop {
                Stop::Add => self.settings.choosing.is_none(),
                Stop::Scan => self.import.running().is_none(),
                _ => true,
            }
    }

    // ------------------------------------------------------------ changes

    /// Does what a press on `stop` does.
    fn press_setting(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        if !self.usable(&stop) {
            return;
        }
        match stop {
            Stop::Themes => {
                self.settings.listing ^= true;
                let handle = self.setting_handle(Stop::Themes, window, cx);
                window.focus(&handle, cx);
            }
            Stop::Theme(name) => self.change_setting(Change::Theme(name), cx),
            Stop::Finish(finish) => self.set_finish(finish, cx),
            Stop::Motion(motion) => self.change_setting(Change::Motion(motion), cx),
            Stop::Style(style) => self.choose_listening_style(style, window, cx),
            Stop::Photos => {
                let on = !self.settings.file.saved.artist_photos;
                self.change_setting(Change::ArtistPhotos(on), cx);
            }
            Stop::Remove(dir) => {
                self.settings.removing = Some(dir);
                // The safe one of the two.
                let keep = self.setting_handle(Stop::Keep, window, cx);
                window.focus(&keep, cx);
            }
            Stop::Keep => self.keep_folder(window, cx),
            Stop::ReallyRemove => {
                if let Some(dir) = self.settings.removing.take() {
                    let page = self.settings.page.clone();
                    window.focus(&page, cx);
                    self.change_setting(Change::RemoveFolder(dir), cx);
                }
            }
            Stop::Add => self.choose_folder(cx),
            Stop::Scan => {
                self.settings.scanned = true;
                self.look_again();
            }
            Stop::Experiments => self.toggle_experiments_panel(window, cx),
            Stop::Shortcuts => self.go(KeyPress::new(Key::Question), window, cx),
            Stop::OpenConfig | Stop::Mend => self.open_place(self.settings.config.clone(), false, cx),
            Stop::OpenConfigFolder => self.open_place(self.settings.config.clone(), true, cx),
            Stop::OpenThemes => self.open_place(self.settings.themes_dir.clone(), false, cx),
            Stop::Again(at) => {
                let again = self.settings.said.iter().find(|said| said.at == at).and_then(|said| said.again.clone());
                if let Some(change) = again {
                    self.change_setting(change, cx);
                }
            }
        }
        cx.notify();
    }

    /// Shows `change` at once and has it put into the file.
    fn change_setting(&mut self, change: Change, cx: &mut Context<Self>) {
        self.settings.edit(change);
        self.use_settings(cx);
    }

    /// Makes the window, and the search for photos, what the file says. The theme
    /// comes by itself.
    fn use_settings(&mut self, cx: &mut Context<Self>) {
        let motion = self.settings.file.saved.motion;
        if self.motion != motion {
            self.motion = motion;
            self.motion_changed(Instant::now());
        }
        self.fetch_photos();
        cx.notify();
    }

    /// Tells the library whether pictures may be looked for on the web, whenever
    /// that is something else than it knows. A pose asks nothing of the web.
    pub(super) fn fetch_photos(&mut self) {
        let wanted = self.settings.file.saved.artist_photos;
        if self.pose.is_none() && self.settings.fetching != Some(wanted) {
            self.settings.fetching = Some(wanted);
            self.tell_library(LibraryCmd::FetchArtistPhotos(wanted));
        }
    }

    pub(super) fn on_settings(&mut self, e: SettingsEvent, cx: &mut Context<Self>) {
        match e {
            // One from before the last edit says nothing about it. The next will.
            SettingsEvent::File(file) if file.answers < self.settings.asked => {}
            // A pose has filled in its own.
            SettingsEvent::File(_) if self.pose.as_deref().and_then(posed).is_some() => {}
            SettingsEvent::File(file) => {
                let s = &mut self.settings;
                let before = std::mem::replace(&mut s.file, file);
                let locked = s.locked();
                s.removing = s.removing.take().filter(|dir| s.file.saved.folders.contains(dir) && !locked);
                s.listing &= s.file.themes.len() > 1 && !locked;
                let problem = s.file.problems.first().filter(|p| !s.open && before.problems.first() != Some(*p));
                if let Some(words) = problem.map(|p| p.to_string()) {
                    self.show_toast(words, cx);
                }
                self.use_settings(cx);
                let roots = self.settings.file.folders.clone().filter(|_| self.settings.given.is_none());
                // The library waits until it hears which there are, also if there are none.
                if let Some(roots) = roots.filter(|roots| *roots != self.roots || before.folders.is_none()) {
                    self.roots = roots.clone();
                    self.tell_library(LibraryCmd::SetRoots(roots));
                }
            }
            SettingsEvent::Said { words, .. } if !self.settings.open => self.show_toast(words, cx),
            SettingsEvent::Said { at, words, again } => {
                eprintln!("phlow: {words}");
                self.settings.say(at, words, again);
                cx.notify();
            }
        }
    }

    pub(super) fn theme_failed(&mut self, error: &ThemeError, cx: &mut Context<Self>) {
        let file = error.file.file_name().unwrap_or_default().to_string_lossy();
        let on_page = format!("{file}, line {}, column {}: {}", error.line, error.column, error.message);
        self.settings.theme_error = Some(on_page.into());
        if !self.settings.open {
            self.show_toast(format!("Theme not loaded: {error}"), cx);
        }
        cx.notify();
    }

    pub(super) fn theme_came(&mut self) {
        self.settings.theme_error = None;
    }

    // ------------------------------------------------------------ folders

    fn keep_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dir) = self.settings.removing.take() {
            let handle = self.setting_handle(Stop::Remove(dir), window, cx);
            window.focus(&handle, cx);
            cx.notify();
        }
    }

    /// Asks the system for a folder. An answer counts whenever it comes, also
    /// after the row has stopped waiting for it.
    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        self.settings.said.retain(|said| said.at != Spot::Folders);
        self.settings.choosing = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CHOOSER).await;
            let _ = this.update(cx, |this, cx| {
                this.settings.choosing = None;
                cx.notify();
            });
        }));
        let options =
            PathPromptOptions { files: false, directories: true, multiple: true, prompt: Some("Add folder".into()) };
        let answer = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.settings.choosing = None;
                match answer {
                    Ok(Ok(chosen)) => this.add_folders(chosen.unwrap_or_default(), cx),
                    Ok(Err(e)) => this.settings.say(Spot::Folders, format!("No folder could be chosen: {e}"), None),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn add_folders(&mut self, chosen: Vec<PathBuf>, cx: &mut Context<Self>) {
        for dir in chosen {
            match dir.to_str() {
                Some(name) => self.change_setting(Change::AddFolder(name.to_owned()), cx),
                None => {
                    let words = format!("The name of {} cannot be written in config.toml.", dir.display());
                    self.settings.say(Spot::Folders, words, None);
                }
            }
        }
    }

    fn folder_is_away(&self, path: &Path) -> bool {
        self.settings.away.as_deref() == Some(path) || self.import.offline().iter().any(|p| p == path)
    }

    /// Opens a file or a folder with what the system has for it, or shows it in
    /// its folder. The system says nothing of one that is not there, so this does.
    fn open_place(&mut self, path: PathBuf, in_folder: bool, cx: &mut Context<Self>) {
        self.settings.said.retain(|said| said.at != Spot::Files);
        let look = path.clone();
        let there = cx.background_spawn(async move { look.exists() });
        cx.spawn(async move |this, cx| {
            let there = there.await;
            let _ = this.update(cx, |this, cx| {
                if !there {
                    this.settings.say(Spot::Files, format!("{} is not there yet.", tilde(&path)), None);
                    cx.notify();
                } else if in_folder && !cfg!(test) {
                    cx.reveal_path(&path);
                } else {
                    cx.open_with_system(&path);
                }
            });
        })
        .detach();
    }

    // ----------------------------------------------------------- the page

    /// The focus handle of `stop`, which is made when it is first drawn.
    fn setting_handle(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) -> FocusHandle {
        if let Some((_, handle, _)) = self.settings.stops.iter().find(|(s, ..)| *s == stop) {
            return handle.clone();
        }
        let handle = cx.focus_handle().tab_index(Control::ALL.len() as isize + 1).tab_stop(true);
        let subs = [
            cx.on_focus(&handle, window, |_, window, cx| redraw(window, cx)),
            cx.on_blur(&handle, window, |_, window, cx| redraw(window, cx)),
        ];
        self.settings.stops.push((stop, handle.clone(), subs));
        handle
    }

    /// The page, in place of the view.
    pub(super) fn settings_page(
        &mut self,
        f: &Frame,
        room: &RoomSample,
        held: &[RoomField],
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.settings.open.then_some(())?;
        let narrow = f.w < NARROW;
        let width = (f.w - if narrow { 32.0 } else { 48.0 }).min(if self.compact(f) { COLUMN.0 } else { COLUMN.1 });
        let top = f.header_top() + CLEAR.0;
        let high = (f.player_top - f.apart - top - CLEAR.1).max(1.0);
        let look = Look {
            ink: hsla(tokens.text_primary),
            soft: hsla(tokens.text_secondary),
            ring: hsla(tokens.focus_ring),
            keyboard: self.by_keyboard(window),
            narrow,
        };
        let display = SharedString::from(self.theme.fonts.display.clone());
        let mut page = Page { look, width, display, rows: Vec::new(), stops: Vec::new() };
        page.rows.push(page.title("Settings", 34.0));
        self.problem_rows(&mut page, window, cx);
        self.appearance_rows(&mut page, window, cx);
        self.photo_rows(&mut page, tokens, window, cx);
        self.folder_rows(&mut page, window, cx);
        self.more_rows(&mut page, window, cx);
        self.file_rows(&mut page, window, cx);
        page.rows.push(div().h(px(24.0)));

        let Page { rows, stops, .. } = page;
        let s = &mut self.settings;
        if self.pose.as_deref() == Some("settings-end") {
            s.scroll.scroll_to_bottom();
        }
        s.shown = stops;
        match s.focused(window).cloned() {
            // What had the keyboard is gone: the page has it.
            Some(stop) if !s.shown.iter().any(|(shown, _)| *shown == stop) => {
                let page = s.page.clone();
                window.defer(cx, move |window, cx| window.focus(&page, cx));
            }
            Some(stop) if s.seen.as_ref() != Some(&stop) => {
                if look.keyboard && let Some((_, row)) = s.shown.iter().find(|(shown, _)| *shown == stop) {
                    s.scroll.scroll_to_item(*row);
                }
                s.seen = Some(stop);
            }
            Some(_) => {}
            None => s.seen = None,
        }
        // The fades are those of the last layout. Another frame puts them right.
        let (places, scroll) = ((0..rows.len()).map(|i| s.scroll.bounds_for_item(i)).collect::<Vec<_>>(), s.scroll.clone());
        let settle = canvas(
            move |_, window, _| {
                if places.iter().enumerate().any(|(i, at): (usize, &Option<Bounds<Pixels>>)| *at != scroll.bounds_for_item(i)) {
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        );
        let rows: Vec<_> = rows.into_iter().enumerate().map(|(i, row)| row.flex_shrink_0().opacity(s.fade(i))).collect();
        let band = (top / f.h.max(1.0), (top + high) / f.h.max(1.0));
        let shade =
            if self.is_flat() { 0.0 } else { words_shade(&self.behind(room, held, band, tokens), band, tokens.text_secondary, 4.5) };
        let list = div()
            .id("settings-page")
            .debug_selector(|| "settings-page".into())
            .role(Role::Group)
            .aria_label("Settings")
            .track_focus(&self.settings.page)
            .absolute()
            // The faces of the rows need a little room.
            .left(px((f.w - width) / 2.0 - ROOM))
            .w(px(width + 2.0 * ROOM))
            .px(px(ROOM))
            .top(px(top))
            .h(px(high))
            .flex()
            .flex_col()
            .track_scroll(&self.settings.scroll)
            .overflow_y_scroll()
            .text_color(look.ink)
            .text_size(px(16.0))
            .line_height(px(22.0))
            .children(rows);
        Some(
            div()
                .absolute()
                .left(px(0.0))
                .top(px(0.0))
                .size_full()
                .when(shade > 0.0, |d| d.bg(hsla(SCRIM).opacity(shade)))
                .child(list)
                .child(settle.absolute().size(px(0.0)))
                .into_any_element(),
        )
    }

    /// What is wrong with the file.
    fn problem_rows(&mut self, page: &mut Page, window: &mut Window, cx: &mut Context<Self>) {
        let problems = self.settings.file.problems.clone();
        if problems.is_empty() {
            return;
        }
        page.rows.push(div().h(px(12.0)));
        for problem in &problems {
            page.alert(problem.to_string().into());
        }
        page.note("Phlow keeps to the last settings that made sense, and changes nothing in the file until this is put right.");
        let open = self.word(page, Stop::Mend, "Open config.toml", window, cx);
        page.rows.push(page.look.line().pl(px(INDENT)).child(open));
    }

    fn appearance_rows(&mut self, page: &mut Page, window: &mut Window, cx: &mut Context<Self>) {
        page.section("Appearance");
        self.theme_rows(page, window, cx);
        page.rule();

        let finish = self.finish_now();
        let finishes = Finish::ALL.map(|v| (v.name(), Stop::Finish(v), v == finish));
        self.choices(page, (Glyph::Glass, "Finish"), &finishes, None, window, cx);
        page.rule();

        let motions = MOTIONS.map(|(name, v)| (name, Stop::Motion(v), v == self.motion));
        self.choices(page, (Glyph::Motion, "Motion"), &motions, None, window, cx);
        self.said_rows(page, Spot::Motion, window, cx);
        page.rule();

        let style = self.experiment(Experiment::Listening).then(|| self.listening_style());
        self.style_rows(page, style, window, cx);
    }

    /// The listening views, each with a picture of it. None is chosen while they are off.
    fn style_rows(&mut self, page: &mut Page, chosen: Option<ListeningStyle>, window: &mut Window, cx: &mut Context<Self>) {
        const TITLE: &str = "Listening artwork";
        let (look, all) = (page.look, ListeningStyle::ALL);
        let width = page.width - INDENT;
        let off = chosen.is_none().then_some("Off. Choose one to turn on Immersive Listening.");
        let mut group = div().id(TITLE).role(Role::RadioGroup).aria_label(TITLE).relative().flex_none();
        group = group.ml(px(INDENT)).w(px(width)).h(px(tiles_height(width, all.len())));
        group = group.when_some(off, |d, off| d.aria_description(off));
        for (style, at) in all.into_iter().zip(tiles(width, all.len())) {
            let on = chosen == Some(style);
            let ink = if on { look.ink } else { look.soft };
            let name = div().text_size(px(12.0)).line_height(px(17.0)).font_weight(FontWeight(if on { 600.0 } else { 500.0 }));
            let tile = self
                .button(page, Stop::Style(style), style.name(), window, cx)
                .role(Role::RadioButton)
                .aria_toggled(toggled(on))
                .absolute()
                .left(px(at.x))
                .top(px(at.y))
                .w(px(at.w))
                .h(px(at.h))
                .flex_col()
                .justify_center()
                .gap(px(3.0))
                .text_color(ink)
                .child(picture(style, ink))
                .child(name.child(style.name()))
                .when(on, |b| b.child(div().absolute().bottom(px(1.0)).w(px(16.0)).h(px(2.0)).bg(look.ink)));
            group = group.child(tile);
        }
        let label = look.pair(Glyph::Expand, TITLE).h(px(ROW)).debug_selector(|| format!("settings-label-{TITLE}"));
        page.rows.push(div().flex().flex_col().flex_shrink_0().child(label).child(group));
        if let Some(off) = off {
            page.note(off);
        }
    }

    /// The theme that is on, and under it the others once they are asked for.
    fn theme_rows(&mut self, page: &mut Page, window: &mut Window, cx: &mut Context<Self>) {
        let look = page.look;
        let themes = self.settings.file.themes.clone();
        let name = self.settings.file.saved.theme.clone();
        // As it was loaded: neither the finish nor a record changes what it is like.
        let t = &self.finishing.loaded().tokens;
        let on = themes.iter().find(|t| t.name == name).cloned();
        let on = on.unwrap_or(ThemeChoice { name: name.clone(), colours: [t.surface_base, t.text_primary, t.accent] });
        let locked = self.settings.locked();
        // With a mistake in the file there is nothing to open the list for.
        let (many, listing) = (themes.len() > 1 && !locked, self.settings.listing);
        let chosen = look.right().child(swatch(on.colours, look.ink)).child(div().min_w(px(0.0)).truncate().child(titled(&on.name)));
        let chosen = chosen.gap(px(12.0)).when(locked, |d| d.opacity(OFF));
        if many {
            let way = icon(if listing { Glyph::ChevronUp } else { Glyph::ChevronDown }, 18.0, look.soft);
            let row = self
                .button(page, Stop::Themes, format!("Theme, {}", on.name), window, cx)
                .aria_expanded(listing)
                .child(look.pair(Glyph::Theme, "Theme"))
                .child(chosen.child(way));
            page.push(row);
        } else {
            page.rows.push(look.row(look.pair(Glyph::Theme, "Theme"), chosen));
        }
        for choice in themes.iter().filter(|_| many && listing) {
            let here = choice.name == name;
            let row = self
                .button(page, Stop::Theme(choice.name.clone()), titled(&choice.name), window, cx)
                .role(Role::RadioButton)
                .aria_toggled(toggled(here))
                .justify_start()
                .pl(px(ROOM + INDENT))
                .child(swatch(choice.colours, look.ink))
                .child(div().min_w(px(0.0)).truncate().child(titled(&choice.name)).text_color(if here { look.ink } else { look.soft }))
                .when(here, |b| b.child(div().ml_auto().child(icon(Glyph::Check, 20.0, look.ink))));
            page.push(row);
        }
        if let Some(words) = self.settings.theme_error.clone() {
            page.alert(words);
            page.note("The last good colours stay until this is put right.");
        }
        self.said_rows(page, Spot::Theme, window, cx);
    }

    /// A row of which one is chosen, with what there is to say about it.
    fn choices(
        &mut self,
        page: &mut Page,
        (glyph, title): (Glyph, &'static str),
        set: &[(&'static str, Stop, bool)],
        note: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let look = page.look;
        let mut choices = div().flex().items_center().mr(px(-5.0)).map(|d| {
            // Where a face is wide, one that has no room goes under the others.
            if look.narrow { d.flex_wrap() } else { d.gap(px(8.0)) }
        });
        for (name, stop, on) in set {
            let choice = self
                .button(page, stop.clone(), *name, window, cx)
                .role(Role::RadioButton)
                .aria_toggled(toggled(*on))
                .justify_center()
                .min_w(px(40.0))
                .px(px(5.0))
                .child(look.words(*name, if *on { look.ink } else { look.soft }))
                .when(*on, |b| b.child(div().absolute().bottom(px(5.0)).w(px(16.0)).h(px(2.0)).bg(look.ink)));
            choices = choices.child(choice);
        }
        // Under the label they begin where it does.
        let choices = choices.ml(px(INDENT - 5.0)).id(title).role(Role::RadioGroup).aria_label(title);
        let choices = choices.when_some(note, |d, note| d.aria_description(note));
        let row = if look.narrow {
            look.line().flex_col().items_start().gap(px(0.0)).pt(px(12.0)).child(look.pair(glyph, title)).child(choices)
        } else {
            // They go under a label that leaves them no room beside it, and then
            // as close to it as in a narrow window.
            let label = look.pair(glyph, title).flex_none().self_start().h(px(ROW)).mb(px(-10.0));
            let label = label.debug_selector(|| format!("settings-label-{title}"));
            look.line().flex_wrap().gap(px(0.0)).child(label).child(choices)
        };
        page.rows.push(row);
        if let Some(note) = note {
            page.note(note);
        }
    }

    fn photo_rows(&mut self, page: &mut Page, tokens: &Tokens, window: &mut Window, cx: &mut Context<Self>) {
        let (look, locked) = (page.look, self.settings.locked());
        page.section("Artists");
        let on = self.settings.file.saved.artist_photos;
        let (photos, artists) = (self.photos.photos.len(), self.snap.artists.len());
        let says = match self.photos.search {
            PhotoSearch::Looking { done, of } if on => format!("Looking, {done} of {of}"),
            PhotoSearch::Done if on => format!("Photos of {photos} of {artists} artists"),
            PhotoSearch::Unreachable if on => "No connection. Phlow will try again.".into(),
            _ => "Looks up your artists and records at MusicBrainz and Wikimedia.".into(),
        };
        let row = self
            .button(page, Stop::Photos, "Photos from the web", window, cx)
            .role(Role::Switch)
            .aria_toggled(toggled(on))
            .aria_description(SharedString::from(says.clone()))
            .child(look.pair(Glyph::Portrait, "Photos from the web"))
            .child(toggle(on, tokens).when(locked, |d| d.opacity(OFF)));
        page.push(row);
        page.note(says);
        self.said_rows(page, Spot::Photos, window, cx);
    }

    fn folder_rows(&mut self, page: &mut Page, window: &mut Window, cx: &mut Context<Self>) {
        let look = page.look;
        let locked = self.settings.locked();
        page.section("Music folders");
        if let Some(given) = self.settings.given.clone() {
            for (i, dir) in given.iter().enumerate() {
                if i > 0 {
                    page.rule();
                }
                let away = self.folder_is_away(dir);
                page.folder(tilde(dir), away, None);
            }
            page.note("For this run only, from the command line. The folders in config.toml stay as they are.");
            page.rule();
        } else if let Some(paths) = self.settings.file.folders.clone() {
            let names = self.settings.file.saved.folders.clone();
            for (i, dir) in names.iter().enumerate() {
                // Listed twice, it is one folder, and goes as one.
                if names[..i].contains(dir) {
                    continue;
                }
                if self.settings.removing.as_ref() == Some(dir) {
                    self.remove_rows(page, dir, window, cx);
                } else {
                    let away = paths.get(i).is_some_and(|path| self.folder_is_away(path));
                    let remove = (!locked).then(|| {
                        self.button(page, Stop::Remove(dir.clone()), format!("Remove {dir}"), window, cx)
                            .flex_none()
                            .justify_center()
                            .w(px(ROW))
                            .mr(px(-11.0))
                            .child(icon(Glyph::Remove, 24.0, look.soft))
                    });
                    page.folder(dir.clone(), away, remove);
                }
                page.rule();
            }
        } else if !locked {
            page.alert("config.toml does not say which folders your music is in. Until you add them, Phlow only shows the songs it knows.".into());
        }
        if !locked && self.settings.given.is_none() {
            let add = self.button(page, Stop::Add, "Add folder", window, cx).child(look.pair(Glyph::Add, "Add folder…"));
            page.push(add);
            page.rule();
        }
        self.said_rows(page, Spot::Folders, window, cx);
        let running = self.import.running();
        let state = match (running, self.import.report()) {
            (Some(p), _) if p.total == 0 => "Looking for music".to_owned(),
            (Some(p), _) => format!("{} of {}", p.done.min(p.total), p.total),
            (None, Some(report)) if self.settings.scanned => outcome(report),
            _ => String::new(),
        };
        let scan = self
            .button(page, Stop::Scan, "Scan again", window, cx)
            .aria_description(SharedString::from(state.clone()))
            .child(look.pair(Glyph::Sync, "Scan again"))
            .child(look.words(state, look.soft));
        page.push(scan);
    }

    /// Asks before a folder goes: its songs do as well.
    fn remove_rows(&mut self, page: &mut Page, dir: &str, window: &mut Window, cx: &mut Context<Self>) {
        let look = page.look;
        let keep = self.word(page, Stop::Keep, "Keep", window, cx);
        let remove = self.word(page, Stop::ReallyRemove, "Remove", window, cx);
        let ask = look.pair(Glyph::MusicFolder, format!("Remove {dir}?")).py(px(8.0));
        // A long path wraps in what the two answers leave it.
        page.rows.push(look.row(ask, look.right().flex_none().child(keep).child(remove)));
        page.note("Its songs leave Phlow. The files stay where they are.");
    }

    fn more_rows(&mut self, page: &mut Page, window: &mut Window, cx: &mut Context<Self>) {
        let look = page.look;
        page.section("More");
        for (stop, glyph, name, key) in [
            (Stop::Experiments, Glyph::Flask, "Experiments", "F10"),
            (Stop::Shortcuts, Glyph::Keyboard, "Keyboard shortcuts", "?"),
        ] {
            if stop == Stop::Shortcuts {
                page.rule();
            }
            let row = self
                .button(page, stop, name, window, cx)
                .aria_keyshortcuts(key)
                .child(look.pair(glyph, name))
                .child(look.words(key, look.soft));
            page.push(row);
        }
    }

    fn file_rows(&mut self, page: &mut Page, window: &mut Window, cx: &mut Context<Self>) {
        let look = page.look;
        page.section("Files");
        let file = self.word(page, Stop::OpenConfig, "Open file", window, cx);
        let folder = self.word(page, Stop::OpenConfigFolder, "Open folder", window, cx);
        page.rows.push(look.row(look.pair(Glyph::Gear, "config.toml"), look.right().child(file).child(folder)));
        page.rule();
        let themes = self.word(page, Stop::OpenThemes, "Open folder", window, cx);
        page.rows.push(look.row(look.pair(Glyph::Theme, "Themes"), look.right().child(themes)));
        self.said_rows(page, Spot::Files, window, cx);
    }

    /// What was said about what is at `at`.
    fn said_rows(&mut self, page: &mut Page, at: Spot, window: &mut Window, cx: &mut Context<Self>) {
        let Some(said) = self.settings.said.iter().find(|said| said.at == at) else { return };
        let (words, again) = (said.words.clone(), said.again.is_some());
        page.alert(words);
        if again && !self.settings.locked() {
            let again = self.word(page, Stop::Again(at), "Try again", window, cx);
            page.rows.push(page.look.line().pl(px(INDENT)).child(again));
        }
    }

    /// The face of `stop`, with its ring. One that cannot be used now takes no
    /// keyboard.
    fn button(
        &mut self,
        page: &mut Page,
        stop: Stop,
        label: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = page.look;
        let handle = self.setting_handle(stop.clone(), window, cx);
        // One of a set is one stop for Tab. The arrows lead to the others.
        let stands = match &stop {
            Stop::Finish(v) => *v == self.finish_now(),
            Stop::Motion(v) => *v == self.motion,
            // Without that listening view none of them is chosen.
            Stop::Style(v) => *v == self.style_stop(),
            Stop::Theme(name) => *name == self.settings.file.saved.theme,
            _ => true,
        };
        let handle = handle.tab_stop(stands);
        let whole = matches!(
            stop,
            Stop::Themes | Stop::Theme(_) | Stop::Photos | Stop::Add | Stop::Scan | Stop::Experiments | Stop::Shortcuts
        );
        let corner = flat::corner(8.0);
        let name = SharedString::from(format!("settings-{stop:?}"));
        let selector = name.to_string();
        let face = div()
            .id(name.clone())
            .debug_selector(move || selector)
            .role(Role::Button)
            .aria_label(label.into())
            .accessibility_id(name)
            .relative()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .min_h(px(ROW))
            .rounded(px(corner))
            .when(whole, |d| d.mx(px(-ROOM)).px(px(ROOM)));
        if !self.usable(&stop) {
            // A row keeps its name in full ink. What stands at its end is weaker,
            // or says that it is busy.
            let row = matches!(stop, Stop::Photos | Stop::Scan | Stop::Add);
            return face.when(!row, |d| d.opacity(OFF));
        }
        let press = stop.clone();
        page.stops.push((stop, page.rows.len()));
        face.track_focus(&handle)
            .cursor_pointer()
            .hover(|s| s.bg(white(HOVER_FILL)))
            .active(|s| s.bg(white(0.16)))
            .on_click(cx.listener(move |this, _, window, cx| this.press_setting(press.clone(), window, cx)))
            .when(look.keyboard && handle.is_focused(window), |b| b.children(inner_rings(8.0, look.ring)))
    }

    /// A word to press.
    fn word(&mut self, page: &mut Page, stop: Stop, label: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let words = page.look.words(label, page.look.ink);
        self.button(page, stop, label, window, cx).flex_none().px(px(8.0)).mx(px(-8.0)).child(words)
    }
}

fn toggled(on: bool) -> Toggled {
    if on { Toggled::True } else { Toggled::False }
}

/// The name of a theme as it is shown: that of a file begins small.
fn titled(name: &str) -> SharedString {
    let mut chars = name.chars();
    chars.next().map_or_else(SharedString::default, |c| format!("{}{}", c.to_uppercase(), chars.as_str()).into())
}

/// The three colours of a theme, side by side. The edge over them keeps one that
/// is like the page from sinking into it.
fn swatch(colours: [Rgba; 3], ink: Hsla) -> Div {
    let corner = px(if flat::on() { 0.0 } else { 3.0 });
    let [ground, words, accent] = colours.map(|c| div().w(px(15.0)).h(px(20.0)).bg(hsla(c.with_alpha(1.0))));
    div()
        .relative()
        .flex()
        .flex_none()
        .child(ground.rounded_l(corner))
        .child(words)
        .child(accent.rounded_r(corner))
        .child(div().absolute().inset_0().rounded(corner).border_1().border_color(ink.opacity(0.18)))
}

/// The colours and the measures of the page in this frame.
#[derive(Clone, Copy)]
struct Look {
    ink: Hsla,
    soft: Hsla,
    ring: Hsla,
    keyboard: bool,
    narrow: bool,
}

/// The rows as they come, and which of them has what the keyboard stops at.
struct Page {
    look: Look,
    width: f32,
    /// The face of the titles.
    display: SharedString,
    rows: Vec<Div>,
    stops: Vec<(Stop, usize)>,
}

impl Look {
    fn line(&self) -> Div {
        div().flex().flex_shrink_0().items_center().justify_between().gap(px(12.0)).min_h(px(ROW))
    }

    /// A row with what can be done at its end, or below where there is no room.
    fn row(&self, label: Div, right: Div) -> Div {
        if !self.narrow {
            return self.line().child(label).child(right);
        }
        let right = right.w_full().min_h(px(ROW)).pl(px(INDENT));
        self.line().flex_col().items_start().gap(px(0.0)).pt(px(12.0)).child(label).child(right)
    }

    /// What stands at the end of a row.
    fn right(&self) -> Div {
        div().flex().min_w(px(0.0)).items_center().gap(px(24.0))
    }

    fn words(&self, words: impl Into<SharedString>, colour: Hsla) -> Div {
        div().flex_none().text_color(colour).text_size(px(15.0)).child(words.into())
    }

    /// A sign and what it is the sign of.
    fn pair(&self, glyph: Glyph, label: impl Into<SharedString>) -> Div {
        div()
            .flex()
            .min_w(px(0.0))
            .gap(px(INDENT - 24.0))
            .items_center()
            .child(div().flex_none().child(icon(glyph, 24.0, self.ink)))
            .child(div().min_w(px(0.0)).child(label.into()))
    }
}

impl Page {
    /// A row that is one button.
    fn push(&mut self, row: Stateful<Div>) {
        self.rows.push(div().child(row));
    }

    fn title(&self, label: &'static str, size: f32) -> Div {
        div()
            .font_family(self.display.clone())
            .font_weight(FontWeight::BOLD)
            .text_size(px(size))
            .line_height(px((size * 1.25).round()))
            .child(label)
    }

    fn section(&mut self, label: &'static str) {
        self.rows.push(self.title(label, 23.0).pt(px(28.0)).pb(px(5.0)));
    }

    fn rule(&mut self) {
        let n = self.rows.len();
        self.rows.push(div().debug_selector(|| format!("settings-rule-{n}")).h(px(1.0)).bg(self.look.ink.opacity(0.13)));
    }

    /// More about the row above.
    fn note(&mut self, words: impl Into<SharedString>) {
        let note = div().pl(px(INDENT)).pb(px(10.0)).text_color(self.look.soft).text_size(px(14.0)).line_height(px(20.0));
        let n = self.rows.len();
        self.rows.push(note.debug_selector(|| format!("settings-note-{n}")).child(words.into()));
    }

    /// A music folder. A long name takes more than one line.
    fn folder(&mut self, name: String, away: bool, remove: Option<Stateful<Div>>) {
        let glyph = if away { Glyph::Alert } else { Glyph::MusicFolder };
        self.rows.push(self.look.line().child(self.look.pair(glyph, name).py(px(8.0))).children(remove));
        if away {
            self.note("Not there now. Connect it again, and its songs are back.");
        }
    }

    /// Something that went wrong.
    fn alert(&mut self, words: SharedString) {
        let row = div()
            .id(words.clone())
            .role(Role::Alert)
            .aria_label(words.clone())
            .flex()
            .gap(px(INDENT - 24.0))
            .py(px(10.0))
            .child(div().flex_none().child(icon(Glyph::Alert, 24.0, self.look.ink)))
            .child(div().min_w(px(0.0)).text_size(px(15.0)).child(words));
        self.rows.push(div().child(row));
    }
}

/// The poses about the page, each with a file of its own making: `settings`,
/// `-themes` with the list open, `-remove` with the question, `-missing` with a
/// folder that is not there, `-mistake` with one in the file, `-said` with a
/// change that was not stored, and `-end` at its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Posed {
    Rest,
    Themes,
    Remove,
    Missing,
    Mistake,
    Said,
}

pub(super) fn posed(pose: &str) -> Option<Posed> {
    Some(match pose.strip_prefix("settings")? {
        "" | "-end" => Posed::Rest,
        "-themes" => Posed::Themes,
        "-remove" => Posed::Remove,
        "-missing" => Posed::Missing,
        "-mistake" => Posed::Mistake,
        "-said" => Posed::Said,
        _ => return None,
    })
}

impl Settings {
    /// Opens the page as `pose` wants it, whatever the real file says.
    fn strike(&mut self, pose: Posed) {
        let theme = |name: &str, [a, b, c]: [[u8; 3]; 3]| ThemeChoice {
            name: name.into(),
            colours: [a, b, c].map(|c| Rgba::rgb8(c[0], c[1], c[2], 1.0)),
        };
        let drive = PathBuf::from("/run/media/disk/Music");
        let glass = phlow_theme::builtin_glass().tokens;
        self.open = true;
        self.file.themes = vec![
            ThemeChoice { name: "glass".into(), colours: [glass.surface_base, glass.text_primary, glass.accent] },
            theme("dusk", [[0x2A, 0x1B, 0x3D], [0xF4, 0xE9, 0xFF], [0xFF, 0x9E, 0x64]]),
            theme("paper", [[0xF3, 0xEE, 0xE2], [0x2B, 0x26, 0x20], [0xB4, 0x3A, 0x2F]]),
        ];
        self.file.saved.theme = "glass".into();
        self.file.saved.folders = vec!["~/Music".into(), drive.display().to_string()];
        self.file.folders = Some(vec!["/home/me/Music".into(), drive.clone()]);
        match pose {
            Posed::Rest => {}
            Posed::Themes => self.listing = true,
            Posed::Remove => self.removing = Some(drive.display().to_string()),
            Posed::Missing => self.away = Some(drive),
            Posed::Mistake => {
                let words = "motion must be \"system\", \"full\" or \"reduced\"".into();
                self.file.problems = vec![Problem { at: Some((8, 10)), words }];
            }
            Posed::Said => {
                let change = Change::Motion(MotionPref::Reduced);
                self.say(Spot::Motion, "Not stored: there is no room left on the disk.", Some(change));
            }
        }
    }
}

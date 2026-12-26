//! Pictures of Phlow on a Mac, without a window: nothing appears on the screen,
//! nothing takes the focus and nothing sounds. The window is GPUI's test window,
//! with the Mac's text and its Metal renderer, which draws into an image.
//!
//! `stills LIBRARY DATA WIDTH HEIGHT FINISH EXPERIMENTS POSE OUT.png [WHEN...]`
//!
//! `DATA` is a folder for the database, `FINISH` glass or flat, `EXPERIMENTS`
//! as for `--experiments`, or `-` for none, and `POSE` as for `--pose`, or `-`.
//! After the pose is ready each `WHEN` is done in turn:
//! `move:X,Y` moves the pointer, `click:X,Y` clicks, `key:NAME` presses a key,
//! `wait:MS` lets time pass and `save:FILE` takes another picture.
//! PHLOW_STILLS_THEME names a theme file. `qa/mac-stills.sh` takes a whole set.
//!
//! The window buttons are the system's, so they are not in the pictures.

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("stills: only for a Mac; elsewhere use qa/shoot.sh");
}

#[cfg(target_os = "macos")]
fn main() {
    mac::main();
}

#[cfg(target_os = "macos")]
mod mac {
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::fd::FromRawFd;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use crossbeam_channel::{never, unbounded};
    use gpui::{
        AnyWindowHandle, AppContext, HeadlessAppContext, InputEvent, KeyDownEvent, Keystroke, Modifiers, MouseButton,
        MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, TextRenderingMode, point, px, size,
    };
    use phlow_audio::NullSink;
    use phlow_library::LibraryConfig;
    use phlow_ui::root::PhlowRoot;
    use phlow_ui::settings::{Saved, SettingsInputs};
    use phlow_ui::{Experiments, Finish, MotionPref, SavedVolume, UiInputs, empty_shared_snapshot};

    /// A frame at 60 Hz, and how long a pose may take.
    const FRAME: Duration = Duration::from_millis(16);
    const PATIENCE: Duration = Duration::from_secs(60);

    struct Stage {
        cx: HeadlessAppContext,
        window: AnyWindowHandle,
        last: Instant,
        /// What the app prints, which says when the pose is ready.
        said: File,
        heard: String,
    }

    impl Stage {
        fn frame(&mut self) {
            let now = Instant::now();
            // The timers of the test platform go by its own clock.
            self.cx.advance_clock(now - self.last);
            self.last = now;
            self.cx.run_until_parked();
            self.cx.update_window(self.window, |_, window, cx| window.simulate_next_frame(cx)).expect("the window is open");
            self.cx.run_until_parked();
            let mut some = [0u8; 4096];
            while let Ok(n @ 1..) = self.said.read(&mut some) {
                self.heard.push_str(&String::from_utf8_lossy(&some[..n]));
            }
            std::thread::sleep(FRAME.saturating_sub(now.elapsed()));
        }

        fn run_for(&mut self, time: Duration) {
            let until = Instant::now() + time;
            while Instant::now() < until {
                self.frame();
            }
        }

        fn send(&mut self, event: PlatformInput) {
            self.cx.update_window(self.window, |_, window, cx| window.dispatch_event(event, cx)).expect("the window is open");
            self.frame();
        }

        fn save(&mut self, to: &Path) {
            // Whatever the last event changed is drawn first.
            self.frame();
            let image = self.cx.capture_screenshot(self.window).expect("Metal draws a picture");
            let (w, h) = image.dimensions();
            image.save(to).expect("the picture can be written");
            eprintln!("stills: {} {w}x{h}", to.display());
        }

        fn act(&mut self, what: &'static str) {
            let (verb, rest) = what.split_once(':').unwrap_or_else(|| panic!("no WHEN: {what}"));
            let at = || {
                let (x, y) = rest.split_once(',').expect("X,Y");
                point(px(x.parse().expect("X")), px(y.parse().expect("Y")))
            };
            let (button, modifiers) = (MouseButton::Left, Modifiers::default());
            match verb {
                "move" => self.send(MouseMoveEvent { position: at(), pressed_button: None, modifiers }.to_platform_input()),
                "click" => {
                    let position = at();
                    self.send(MouseMoveEvent { position, pressed_button: None, modifiers }.to_platform_input());
                    let down = MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false };
                    self.send(down.to_platform_input());
                    self.send(MouseUpEvent { button, position, modifiers, click_count: 1 }.to_platform_input());
                }
                "key" => {
                    let keystroke = Keystroke::parse(rest).expect("a key");
                    self.send(KeyDownEvent { keystroke, is_held: false, prefer_character_input: false }.to_platform_input());
                }
                "wait" => self.run_for(Duration::from_millis(rest.parse().expect("milliseconds"))),
                "save" => self.save(Path::new(rest)),
                _ => panic!("no WHEN: {what}"),
            }
        }
    }

    /// Lets the process read its own standard output.
    fn own_output() -> File {
        let mut ends = [0; 2];
        // SAFETY: plain calls on descriptors that this function has just made.
        unsafe {
            assert_eq!(libc::pipe(ends.as_mut_ptr()), 0);
            assert!(libc::dup2(ends[1], 1) >= 0);
            libc::close(ends[1]);
            libc::fcntl(ends[0], libc::F_SETFL, libc::O_NONBLOCK);
            File::from_raw_fd(ends[0])
        }
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let [library, data, w, h, finish, experiments, pose, out, when @ ..] = &args[..] else {
            eprintln!("usage: stills LIBRARY DATA WIDTH HEIGHT glass|flat EXPERIMENTS|- POSE|- OUT.png [WHEN...]");
            std::process::exit(2);
        };
        let viewport: (f32, f32) = (w.parse().expect("WIDTH"), h.parse().expect("HEIGHT"));
        let finish = Finish::from_key(finish).expect("glass or flat");
        let experiments = match experiments.as_str() {
            "-" => Experiments::none(),
            list => Experiments::parse(list).expect("experiments"),
        };
        let pose = (pose != "-").then(|| pose.clone());
        let theme = match std::env::var_os("PHLOW_STILLS_THEME") {
            Some(file) => phlow_theme::load(Path::new(&file)).expect("a theme"),
            None => phlow_theme::builtin_glass(),
        };

        let said = own_output();
        let roots = vec![PathBuf::from(library)];
        let config = LibraryConfig { data_dir: PathBuf::from(data), roots: roots.clone() };
        let (library, library_events) = phlow_library::spawn_for_one_run(config, false);
        let (audio, audio_events) = phlow_audio::spawn(Box::new(NullSink::realtime()), true);
        phlow_audio::provide_aside(|| Box::new(NullSink::realtime()), true);
        let inputs = UiInputs {
            library,
            library_events,
            audio,
            audio_events,
            settings: SettingsInputs { given: Some(roots.clone()), ..SettingsInputs::alone(Saved::default()) },
            shared: empty_shared_snapshot(),
            viewport,
            roots,
            theme: Arc::new(theme),
            motion: MotionPref::Full,
            portal: never(),
            on_battery: || false,
            media: never(),
            volume: SavedVolume::default(),
            save_volume: unbounded().0,
            browse: None,
            save_browse: unbounded().0,
            experiments,
            save_experiments: unbounded().0,
            finish,
            save_finish: unbounded().0,
            at_quit: None,
            started: Instant::now(),
            pose: pose.clone(),
            bench: None,
        };

        let text = gpui_platform::current_platform(true).text_system();
        let mut cx = HeadlessAppContext::with_platform(text, Arc::new(()), gpui_platform::current_headless_renderer);
        // The library, the engine and the decoder have threads of their own.
        cx.allow_parking();
        cx.update(|cx| cx.set_text_rendering_mode(TextRenderingMode::Grayscale));
        let window = cx
            .open_window(size(px(viewport.0), px(viewport.1)), |window, cx| cx.new(|cx| PhlowRoot::new(window, cx, inputs)))
            .expect("a test window");
        let mut stage = Stage { cx, window: window.into(), last: Instant::now(), said, heard: String::new() };

        let began = Instant::now();
        let mut ready = true;
        match &pose {
            None => stage.run_for(Duration::from_secs(4)),
            Some(pose) => {
                let line = format!("phlow: pose-ready {pose} ");
                while !stage.heard.contains(&line) && ready {
                    stage.frame();
                    ready = began.elapsed() < PATIENCE;
                }
            }
        }
        if !ready {
            eprintln!("stills: not ready after {PATIENCE:?}; the picture shows how far it came");
        }
        stage.save(Path::new(out));
        for what in when {
            // Kept until the process ends.
            stage.act(what.clone().leak());
        }
        eprint!("{}", stage.heard);
        let _ = std::io::stderr().flush();
        // The threads end with the process: there is nothing here to keep.
        // SAFETY: ends the process at once.
        unsafe { libc::_exit(if ready { 0 } else { 1 }) }
    }
}

//! `phlow`: reads the config and flags, starts the library and audio engines,
//! then hands the UI plain values and channel endpoints.

#[cfg(target_os = "macos")]
mod battery;
#[cfg(target_os = "macos")]
mod heap;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use crossbeam_channel::unbounded;
use phlow_app::args::parse_args;
use phlow_app::config::data_dir;
#[cfg(target_os = "linux")]
use phlow_app::desktop::Desktop;
use phlow_app::desktop::Heard;
use phlow_app::keeper::{Files, Keeper};
use phlow_app::state::{self, Saver, Senders};
#[cfg(target_os = "linux")]
use phlow_audio::{PipeWireSink, Sink};
use phlow_library::LibraryConfig;
use phlow_ui::settings::SettingsInputs;
use phlow_ui::{UiExit, UiInputs, empty_shared_snapshot};

/// Window size when no `--width`/`--height` is given, in logical pixels.
const DEFAULT_VIEWPORT: (f32, f32) = (1440.0, 960.0);

/// GPUI and wgpu say what went wrong with a live picture to a logger only, and a run that
/// measures has to hear it.
struct Said;

impl log::Log for Said {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("{}: {}: {}", record.level(), record.target(), record.args());
        }
    }

    fn flush(&self) {}
}

// Both the player and search previews get their own output. PipeWire connects
// on the first Play, and a failure there is retried on the next Play.
#[cfg(target_os = "linux")]
fn output() -> PipeWireSink {
    PipeWireSink::lazy("phlow")
}

#[cfg(target_os = "macos")]
fn output(silent: bool) -> Box<dyn phlow_audio::Sink> {
    if silent {
        Box::new(phlow_audio::NullSink::realtime())
    } else {
        Box::new(phlow_audio::CoreAudioSink::default())
    }
}

/// Has glibc give back what is freed. By itself it keeps a heap for each busy thread, and what
/// it takes for large grows with what is freed, up to 32 MiB, so covers and sheets stay in those
/// heaps: 50 to 100 MB that nobody uses (mallopt(3)). Set by hand, the threshold no longer moves.
///
/// The threshold is not lower because of a scan: with 256 KiB every cover that is decoded is
/// mapped anew, and 3000 songs took 0.1 s and 0.5 s of processor time more. Two heaps cost that
/// scan nothing here.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn keep_little() {
    for (what, value) in [(libc::M_MMAP_THRESHOLD, 4 << 20), (libc::M_TRIM_THRESHOLD, 8 << 20), (libc::M_ARENA_MAX, 2)] {
        // SAFETY: it only changes how glibc gives out memory, and no other thread is here yet.
        unsafe { libc::mallopt(what, value) };
    }
}

fn main() -> ExitCode {
    // Before anything has asked for much.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    keep_little();
    let started = Instant::now();
    let env_mute = std::env::var("PHLOW_MUTE").is_ok_and(|v| !v.is_empty() && v != "0");
    let args = match parse_args(std::env::args().skip(1).collect(), env_mute) {
        Ok(a) => a,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    if args.pose.is_some() {
        let _ = log::set_logger(&Said).map(|()| log::set_max_level(log::LevelFilter::Warn));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));

    let data = args.data.clone().unwrap_or_else(|| data_dir(&home));

    // What is in the files is read here, before the UI thread exists.
    let files = Files::of(&home, &data, args.is_a_player());
    let (config, themes_dir) = (files.config.clone(), files.themes.clone());
    let (keeper, theme, wrong) = Keeper::open(files);
    let file = keeper.state().clone();
    for problem in &file.problems {
        eprintln!("phlow: {problem}");
    }
    if let Some(e) = &wrong {
        eprintln!("phlow: theme not loaded: {e}");
    }
    let given = (!args.library.is_empty()).then(|| args.library.clone());

    let state_file = args
        .is_a_player()
        .then(|| state::state_file(&home, args.data.as_deref(), std::env::var_os("XDG_STATE_HOME")));
    let left = state_file.as_deref().map(state::load).unwrap_or_default();
    let experiments = args.experiments.unwrap_or(left.experiments);

    // The scan can finish listing folders before the window applies its first settings.
    // Where nobody can say where the music is, the library shows what it had.
    let early = experiments.active(phlow_ui::Experiment::Import);
    let cfg = |roots: &Vec<PathBuf>| LibraryConfig { data_dir: data.clone(), roots: roots.clone() };
    let (library, library_events) = match (&given, &file.folders) {
        (Some(roots), _) => phlow_library::spawn_for_one_run(cfg(roots), early),
        (None, Some(roots)) => phlow_library::spawn_with_early_import(cfg(roots), early),
        (None, None) => phlow_library::spawn_waiting(data.clone(), early),
    };
    let roots = given.clone().or_else(|| file.folders.clone()).unwrap_or_default();

    #[cfg(target_os = "linux")]
    let sink = output();
    #[cfg(target_os = "linux")]
    let (heard_by, stream) = (sink.metrics(), sink.stream_info());
    #[cfg(target_os = "linux")]
    let (main_output, preview) = (Box::new(sink), || -> Box<dyn Sink> { Box::new(output()) });
    #[cfg(target_os = "macos")]
    let (main_output, preview) = {
        // QA poses, benchmarks and muted runs must never open the Mac's device.
        let silent = args.mute || !args.is_a_player();
        (output(silent), move || output(silent))
    };
    let (audio, audio_events) = phlow_audio::spawn(main_output, args.mute);
    phlow_audio::provide_aside(preview, args.mute);

    let motion = file.saved.motion;
    let (keeping, ends) = keeper.start(wrong);
    let settings = SettingsInputs {
        file,
        given,
        config,
        themes_dir,
        ask: ends.ask,
        heard: ends.heard,
        themes: ends.themes,
    };

    let (saver, save) = state_file.map(Saver::start).unzip();
    let save = save.unwrap_or_else(|| Senders {
        volume: unbounded().0,
        browse: unbounded().0,
        experiments: unbounded().0,
        finish: unbounded().0,
    });

    // What was asked for last gets on the disk. On a Mac the process ends inside `run`, so it is
    // done there, and elsewhere when the window is gone.
    let finish = move || {
        keeping.finish();
        if let Some(saver) = saver {
            saver.finish();
        }
    };
    let mut finish: Option<Box<dyn FnOnce()>> = Some(Box::new(finish));
    let at_quit = if cfg!(target_os = "macos") { finish.take() } else { None };

    let shared = empty_shared_snapshot();
    #[cfg(target_os = "linux")]
    let (desktop, heard) = if args.is_a_player() {
        let (desktop, heard) = Desktop::start(&audio, shared.clone(), data);
        (Some(desktop), heard)
    } else {
        (None, Heard::nothing())
    };
    #[cfg(target_os = "macos")]
    let heard = Heard::nothing();

    // A run that measures keeps one pace, whatever the Mac hangs on.
    #[cfg(target_os = "macos")]
    let on_battery: fn() -> bool = if args.is_a_player() { battery::on_battery } else { || false };
    #[cfg(target_os = "linux")]
    let on_battery: fn() -> bool = || false;

    let viewport = (
        args.width.unwrap_or(DEFAULT_VIEWPORT.0),
        args.height.unwrap_or(DEFAULT_VIEWPORT.1),
    );
    #[cfg(target_os = "linux")]
    let measures = args.pose.is_some();
    let exit = phlow_ui::run(UiInputs {
        library,
        library_events,
        audio,
        audio_events,
        settings,
        shared,
        viewport,
        roots,
        theme,
        motion,
        portal: heard.portal,
        media: heard.media,
        on_battery,
        volume: left.volume,
        save_volume: save.volume,
        browse: left.browse,
        save_browse: save.browse,
        experiments,
        save_experiments: save.experiments,
        finish: args.finish.unwrap_or(left.finish),
        save_finish: save.finish,
        at_quit,
        started,
        pose: args.pose,
        bench: (args.bench || args.seconds.is_some()).then_some(phlow_ui::BenchSettings { seconds: args.seconds }),
    });
    if let Some(finish) = finish {
        finish();
    }
    #[cfg(target_os = "linux")]
    drop(desktop);
    #[cfg(target_os = "linux")]
    if measures && heard_by.callbacks() > 0 {
        println!(
            "sound: {} callbacks, asked to be of {} frames, the longest {:.0} us; {} underruns, {} blocks held; {} streams",
            heard_by.callbacks(),
            stream.requested_quantum(),
            stream.longest_callback().as_secs_f64() * 1e6,
            heard_by.underruns(),
            heard_by.held_blocks(),
            stream.stream_creations(),
        );
    }
    match exit {
        UiExit::Closed => ExitCode::SUCCESS,
        UiExit::Failed(_) => ExitCode::FAILURE,
    }
}

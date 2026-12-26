//! Command-line flags.

use std::path::PathBuf;

use phlow_ui::{Experiments, Finish};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Args {
    /// Silence at the sink (`--mute` or `PHLOW_MUTE=1`).
    pub mute: bool,
    pub bench: bool,
    /// Music folders replacing `music_dirs` (repeatable).
    pub library: Vec<PathBuf>,
    /// Data folder replacing `~/.local/share/phlow`.
    pub data: Option<PathBuf>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    /// A deterministic state for screenshots.
    pub pose: Option<String>,
    /// The experiments that are on, in place of those of the last run: `all`, or
    /// names with commas between them.
    pub experiments: Option<Experiments>,
    /// What the surfaces are made of, in place of what the last run had.
    pub finish: Option<Finish>,
    /// How long a pose that measures goes on.
    pub seconds: Option<f32>,
}

impl Args {
    /// Whether this is somebody's player. A pose and a bench are not: they are
    /// the same on every run, leave nothing behind, and would take the media keys
    /// from the player that is.
    pub fn is_a_player(&self) -> bool {
        self.pose.is_none() && !self.bench
    }
}

pub const USAGE: &str = "usage: phlow [--mute] [--library DIR]... [--data DIR] [--width PX] [--height PX] [--pose NAME] [--experiments all|NAME,...] [--finish glass|flat] [--seconds N] [--bench]";

/// Parses the flags after the program name. `env_mute` is `PHLOW_MUTE=1`.
pub fn parse_args(args: Vec<String>, env_mute: bool) -> Result<Args, String> {
    let mut a = Args { mute: env_mute, ..Args::default() };
    let mut it = args.into_iter();
    while let Some(flag) = it.next() {
        let mut value = |name: &str| it.next().ok_or_else(|| format!("{name} needs a value\n{USAGE}"));
        match flag.as_str() {
            "--mute" => a.mute = true,
            "--bench" => a.bench = true,
            "--library" => a.library.push(PathBuf::from(value("--library")?)),
            "--data" => a.data = Some(PathBuf::from(value("--data")?)),
            "--pose" => a.pose = Some(value("--pose")?),
            "--experiments" => {
                let tried = Experiments::parse(&value("--experiments")?);
                a.experiments = Some(tried.map_err(|e| format!("no experiment is called {e:?}\n{USAGE}"))?);
            }
            "--finish" => {
                let v = value("--finish")?;
                a.finish = Some(Finish::from_key(&v).ok_or_else(|| format!("--finish wants glass or flat, not {v:?}\n{USAGE}"))?);
            }
            "--seconds" => {
                let v = value("--seconds")?;
                let seconds = v.parse::<f32>().ok().filter(|s| (1.0..=86_400.0).contains(s));
                a.seconds = Some(seconds.ok_or_else(|| format!("--seconds wants 1 to 86400, not {v:?}\n{USAGE}"))?);
            }
            "--width" | "--height" => {
                let v = value(&flag)?;
                let px = v
                    .parse::<f32>()
                    .ok()
                    .filter(|p| p.is_finite() && *p >= 1.0)
                    .ok_or_else(|| format!("{flag} wants a size in pixels, not {v:?}\n{USAGE}"))?;
                if flag == "--width" { a.width = Some(px) } else { a.height = Some(px) }
            }
            "-h" | "--help" => return Err(USAGE.to_string()),
            other => return Err(format!("unknown flag {other:?}\n{USAGE}")),
        }
    }
    Ok(a)
}

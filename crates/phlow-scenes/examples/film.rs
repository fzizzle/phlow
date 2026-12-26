//! Films a scene without a window: raw pictures go to standard output, and one line of JSON for
//! each song to standard error, which says where its sleeve and its words belong.
//!
//! `film SCENE WIDTH HEIGHT RATE [SOUND COVER WIDTH HEIGHT START SECONDS WORDS NTH OF]...`
//!
//! `SOUND` is a whole song as `f32le` in stereo at 48 kHz, `COVER` is raw RGBA, and `WORDS` is how
//! wide the title is, in its own type sizes; 0 leaves the words out. The song is the `NTH` from 0 of
//! `OF` on its record.

#[path = "../tests/common/mod.rs"]
mod common;

use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use phlow_audio::{RowsBuilder, StreamSpec};
use phlow_scenes::{
    Clock, Cover, PLAIN, Rect, Scene, Song, Space, Stand, counterpoint, painted_wall, still_water,
};

const RATE: u32 = 48_000;

struct Take {
    song: Arc<Song>,
    ratio: f32,
    start: f64,
    seconds: f64,
    words: f32,
}

fn take(key: u64, given: &[String], picture: bool) -> Result<Take> {
    let [sound, cover, w, h, start, seconds, words, nth, of] = given else {
        bail!("a song is told by nine words");
    };
    let bytes = std::fs::read(sound).with_context(|| sound.clone())?;
    let samples: Vec<f32> = bytes
        .as_chunks()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let mut builder = RowsBuilder::new(StreamSpec {
        rate: RATE,
        channels: 2,
    });
    for some in samples.chunks(RATE as usize) {
        builder.feed(some);
    }
    let size = [w.parse()?, h.parse()?];
    let read = Cover::read(&std::fs::read(cover)?, size, picture).context("not a cover")?;
    let length = samples.len() as f64 / 2.0 / f64::from(RATE);
    Ok(Take {
        ratio: read.ratio,
        song: Arc::new(Song {
            key,
            record: format!("Record {cover}").into(),
            seed: format!("Record {cover}\nSong {sound}").into(),
            cover: Arc::new(read),
            rows: builder.finish().map(Arc::new),
            length,
            place: (nth.parse()?, of.parse()?),
        }),
        start: start.parse()?,
        seconds: seconds.parse()?,
        words: words.parse()?,
    })
}

fn scene(name: &str) -> Result<&'static Scene> {
    Ok(match name {
        "plain" => &PLAIN,
        "counterpoint" => &counterpoint::SCENE,
        "still-water" => &still_water::SCENE,
        "painted-wall" => &painted_wall::SCENE,
        _ => bail!("no scene is called {name}"),
    })
}

fn main() -> Result<()> {
    let given: Vec<String> = std::env::args().skip(1).collect();
    let [name, width, height, rate, songs @ ..] = given.as_slice() else {
        bail!(
            "film SCENE WIDTH HEIGHT RATE [SOUND COVER WIDTH HEIGHT START SECONDS WORDS NTH OF]..."
        );
    };
    let scene = scene(name)?;
    let (size, rate): ([u32; 2], f64) = ([width.parse()?, height.parse()?], rate.parse()?);
    let takes = songs
        .chunks(9)
        .zip(1..)
        .map(|(given, key)| take(key, given, scene.picture))
        .collect::<Result<Vec<_>>>()?;

    let window = size.map(|v| v as f32);
    let began = Instant::now();
    let mut out = std::io::stdout().lock();
    let (mut bench, mut before) = (None::<common::Bench>, 0.0);
    for (i, take) in takes.iter().enumerate() {
        let bar = window[1] - if window[0] >= 900.0 { 110.0 } else { 112.0 };
        let place = (scene.place)(&Space {
            size: window,
            bar,
            ratio: take.ratio,
        });
        let mut words = place.words;
        // As the app does with long titles. A letter is .56 of its size wide.
        match (take.words / 0.56).round() as u32 {
            0..=14 => {}
            15..=25 => words.title = words.long[0],
            _ => words.title = words.long[1],
        }
        let (wide, high) = (
            take.words * words.title,
            words.title * 1.16 + 5.0 + words.credit * 1.4,
        );
        let at = Rect {
            x: words.at.x
                + if words.centred {
                    (words.at.w - wide) / 2.0
                } else {
                    0.0
                },
            y: words.at.y
                + match words.stand {
                    Stand::Top => 0.0,
                    Stand::Middle => (words.at.h - high) / 2.0,
                    Stand::Bottom => words.at.h - high,
                },
            w: wide,
            h: high,
        };
        let s = place.sleeve;
        eprintln!(
            r#"{{"sleeve":[{},{},{},{}],"words":[{},{},{},{}],"title":{},"credit":{},"centred":{}}}"#,
            s.x, s.y, s.w, s.h, at.x, at.y, at.w, at.h, words.title, words.credit, words.centred
        );

        let mut inputs = common::inputs(take.song.clone(), window);
        inputs.next = takes.get(i + 1).map(|next| next.song.clone());
        inputs.every = Duration::from_secs_f64(1.0 / rate);
        inputs.clock = Clock {
            position: take.start,
            at: began + Duration::from_secs_f64(before),
            playing: true,
        };
        inputs.layout.sleeve = place.sleeve;
        inputs.layout.bar = bar;
        inputs.layout.words = if take.words > 0.0 {
            at
        } else {
            Rect::default()
        };
        let bench = bench.get_or_insert_with(|| common::Bench::new(scene, inputs.clone(), size));
        bench.feed.set(inputs);
        for picture in 0..(take.seconds * rate).round() as u32 {
            let now = before + f64::from(picture) / rate;
            bench.feed.hold(began + Duration::from_secs_f64(now));
            bench.draw();
            anyhow::ensure!(bench.size() == size, "drawn at {:?}", bench.size());
            out.write_all(bench.pixels().as_flattened())?;
        }
        before += take.seconds;
    }
    Ok(())
}

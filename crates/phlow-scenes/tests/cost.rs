//! What a scene costs on this computer, in real time and without a window: 600 pictures at 60 a
//! second in 3024x1964, then ten songs of 3 s. Run it in release, alone:
//! `cargo test --release -p phlow-scenes --test cost -- --ignored --nocapture --test-threads 1`

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Card, inputs, song, stereo};
use phlow_live::{FORMAT, Frame, Picture, wgpu};
use phlow_scenes::{Clock, Cover, Feed, Inputs, Scene, Song, Space, painted_wall, still_water};

const SIZE: [u32; 2] = [3024, 1964];
const EVERY: Duration = Duration::from_nanos(16_666_667);

/// Milliseconds of each picture.
#[derive(Default)]
struct Times {
    draw: Vec<f64>,
    /// With the encoder, `finish` and `submit`.
    thread: Vec<f64>,
    /// From submit until the card has done it, to about .05 ms: Apple's chips take no timestamps
    /// between passes.
    done: Vec<f64>,
}

struct Stage {
    card: Card,
    feed: Arc<Feed>,
    picture: Box<dyn Picture>,
    target: Option<wgpu::Texture>,
    next: Instant,
}

impl Stage {
    fn draw(&mut self, times: &mut Times) {
        std::thread::sleep(self.next.saturating_duration_since(Instant::now()));
        // After a late one the count begins anew: a scene leaves out a picture that comes early.
        let now = Instant::now();
        let late = now > self.next + EVERY / 8;
        self.next = if late { now } else { self.next } + EVERY;
        let Card { device, queue } = &self.card;
        let size = self.picture.size(SIZE);
        let fresh = !matches!(&self.target, Some(t) if [t.width(), t.height()] == size);
        if fresh {
            println!("the picture has {size:?} pixels");
            self.target = Some(device.create_texture(&wgpu::TextureDescriptor {
                label: Some("cost"),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            }));
        }
        let target = self
            .target
            .as_ref()
            .unwrap()
            .create_view(&Default::default());
        let start = Instant::now();
        let mut encoder = device.create_command_encoder(&Default::default());
        let before = Instant::now();
        let drawn = self
            .picture
            .draw(&mut Frame {
                device,
                queue,
                encoder: &mut encoder,
                target: &target,
                size,
                fresh,
            })
            .expect("a picture");
        let draw = before.elapsed();
        assert!(drawn, "it moves all the time");
        queue.submit([encoder.finish()]);
        let sent = Instant::now();
        while !device.poll(wgpu::PollType::Poll).unwrap().is_queue_empty() {
            std::thread::sleep(Duration::from_micros(50));
        }
        let ms = |time: Duration| time.as_secs_f64() * 1e3;
        times.draw.push(ms(draw));
        times.thread.push(ms(sent - start));
        times.done.push(ms(sent.elapsed()));
    }
}

fn say(name: &str, times: &Times) {
    for (what, all) in [
        ("draw", &times.draw),
        ("draw and submit", &times.thread),
        ("submit to done", &times.done),
    ] {
        let mut all = all.clone();
        all.sort_by(f64::total_cmp);
        if let Some(most) = all.last() {
            let at = |share: usize| all[(all.len() * share / 100).min(all.len() - 1)];
            println!(
                "{name}, {what}: median {:.3} ms, 99% {:.3}, longest {most:.3}, of {}",
                at(50),
                at(99),
                all.len()
            );
        }
    }
}

fn cover(key: u64, picture: bool) -> Cover {
    let side = 512;
    let tones = [[196, 52, 38], [38, 58, 148], [226, 196, 60], [60, 140, 110]];
    let rgba: Vec<u8> = (0..side * side)
        .flat_map(|i| {
            let [x, y] = [i % side, i / side].map(|v| v as f32 / side as f32);
            let tone = usize::from((x - 0.6).hypot(y - 0.4) < 0.22) + 2 * usize::from(y > 0.7);
            let [r, g, b] = tones[(tone + key as usize) % 4];
            [r, g, b, 255]
        })
        .collect();
    Cover::read(&rgba, [side as u32; 2], picture).expect("a cover")
}

fn measure(name: &str, scene: &Scene) {
    let rows = stereo(60.0, |t| {
        let tone = |hz: f64| (t * hz * std::f64::consts::TAU).sin();
        let kick = 0.8 * (-9.0 * (t % 0.5)).exp() * tone(52.0);
        [(0.4 * (0.4 * tone(110.0) + 0.2 * tone(880.0) + 0.1 * tone(5000.0) + kick)) as f32; 2]
    });
    let songs: Vec<Arc<Song>> = (0..12)
        .map(|key| {
            let one = song(key, cover(key, scene.picture), Some(rows.clone()), 60.0);
            let mut one = Arc::into_inner(one).unwrap();
            // Each from a record of its own.
            (one.record, one.seed) = (format!("{key}").into(), format!("{key} song").into());
            Arc::new(one)
        })
        .collect();
    let window = SIZE.map(|side| side as f32 / 2.0);
    let bar = window[1] - 110.0;
    let place = (scene.place)(&Space {
        size: window,
        bar,
        ratio: 1.0,
    });
    let play = |nth: usize, position: f64| -> Inputs {
        let mut inputs = inputs(songs[nth].clone(), window);
        inputs.next = songs.get(nth + 1).cloned();
        (inputs.layout.scale, inputs.layout.bar) = (2.0, bar);
        (inputs.layout.sleeve, inputs.layout.words) = (place.sleeve, place.words.at);
        inputs.clock = Clock {
            position,
            at: Instant::now(),
            playing: true,
        };
        inputs
    };

    // The time runs as in the app, so a worker prepares the songs.
    let card = Card::open();
    let feed = Feed::new(play(0, 20.0), Arc::new(|| {}));
    let before = Instant::now();
    let picture = (scene.build)(feed.clone())(&card.device, &card.queue).expect("a scene");
    println!("{name}: built in {:.0?}", before.elapsed());
    let mut stage = Stage {
        card,
        feed,
        picture,
        target: None,
        next: Instant::now(),
    };
    (0..60).for_each(|_| stage.draw(&mut Times::default()));
    let mut usual = Times::default();
    (0..600).for_each(|_| stage.draw(&mut usual));
    say(name, &usual);
    let (mut changes, mut first) = (Times::default(), Times::default());
    for nth in 1..=10 {
        stage.feed.set(play(nth, 0.0));
        stage.draw(&mut first);
        (1..180).for_each(|_| stage.draw(&mut changes));
    }
    say(&format!("{name}, first picture of ten songs"), &first);
    say(&format!("{name}, the 3 s after it"), &changes);
}

#[test]
#[ignore = "measures time"]
fn what_still_water_costs() {
    measure("still water", &still_water::SCENE);
}

#[test]
#[ignore = "measures time"]
fn what_painted_wall_costs() {
    measure("painted wall", &painted_wall::SCENE);
}

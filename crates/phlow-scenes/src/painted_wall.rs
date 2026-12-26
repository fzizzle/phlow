//! Painted Wall: the playing song paints the wall behind its sleeve, stroke by stroke.

mod calm;
mod course;
mod easel;
mod light;
mod palette;
mod prepare;
mod strokes;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

use phlow_live::{Build, Frame, Picture, wgpu};

use crate::kit::fit;
use crate::prepares::Prepares;
use crate::{Beat, Feed, Inputs, Layout, Place, Rect, Scene, Song, Space, Stand, Words};

use course::{Act, Course, Moment};
use easel::{Easel, Glow};
use light::Room;
use prepare::{Prepared, prepare};
use strokes::Wall;

pub const SCENE: Scene = Scene {
    build,
    place,
    fade: Duration::from_millis(420),
    button: false,
    hand: true,
    picture: false,
    edge: true,
    above_100: 2,
};

/// Pixels of a sheet at most.
const MOST: f32 = 3.5e6;
/// On a chip that shares the computer's memory, also this share of the window's pixels at most.
const SHARED: f32 = 0.75;
/// Lower quality never takes the sleeve below so many pixels: the bristles need them.
const LEAST: f32 = 200.0;
/// Another window counts once it has stood for so long.
const SETTLED: Duration = Duration::from_millis(180);
/// The brightest wall under the words, as the shader counts it: encoded by a square root. On the
/// screen white has a contrast of 6.3 on it, and white at .88 one of 5.3.
const CAP: f32 = 0.14;

fn build(feed: Arc<Feed>) -> Arc<Build> {
    Arc::new(move |device, queue| Ok(Box::new(PaintedWall::new(feed.clone(), device, queue)?)))
}

/// The sleeve has the same area whatever its shape and is never cropped.
fn place(space: &Space) -> Place {
    let [w, h] = space.size.map(|v| v.max(1.0));
    let free = space.bar.clamp(1.0, h);
    let side = free < 430.0 && w > 620.0;
    let big = if side {
        26.0
    } else {
        (w.min(free * 1.5) * 0.029).clamp(22.0, 46.0)
    };
    let small = (big * 0.56).clamp(14.0, 20.0);
    let line = 2.38 * big + 5.0 + 1.4 * small;

    let tall = free * if side { 0.74 } else { 0.66 };
    let wide = w * if side { 0.52 } else { 0.84 };
    let a = if side {
        tall
    } else {
        tall.min(w * if w < 560.0 { 0.80 } else { 0.66 })
    };
    let root = space.ratio.max(1e-3).sqrt();
    let over = (a * root / wide).max(a / root / tall).max(1.0);
    let (sw, sh) = (
        (a * root / over).round().max(1.0),
        (a / root / over).round().max(1.0),
    );

    let (x, y, at) = if side {
        let width = 360f32.min(w - sw - 90.0).max(0.0);
        let (x, y) = ((w - sw - width - 34.0) / 2.0, (free - sh) / 2.0 + 6.0);
        let top = y + (sh - line) / 2.0;
        (
            x,
            y,
            Rect {
                x: x + sw + 34.0,
                y: top,
                w: width,
                h: line.min(free - 8.0 - top).max(0.0),
            },
        )
    } else {
        let gap = (a * 0.052).max(18.0);
        let width = (sw * 1.5).max(300.0).min(w - 40.0).max(0.0);
        let y = ((free - sh - gap - big * 1.2 - small * 1.4) * 0.56).max(16.0);
        let top = (y + sh + gap).round();
        let at = Rect {
            x: (w - width) / 2.0,
            y: top,
            w: width,
            h: line.min(free - 8.0 - top).max(0.0),
        };
        ((w - sw) / 2.0, y, at)
    };
    Place {
        sleeve: Rect {
            x: x.round(),
            y: y.round(),
            w: sw,
            h: sh,
        },
        words: Words {
            at,
            stand: if side { Stand::Middle } else { Stand::Top },
            centred: !side,
            title: big,
            long: [big; 2],
            credit: small,
            album: true,
            resting: false,
            artist: 1.0,
            swap: Duration::from_millis(300),
        },
    }
}

/// What the sheets are painted for.
#[derive(Clone, Copy, Debug)]
struct Shape {
    layout: Layout,
    pixels: [u32; 2],
    quality: f32,
}

impl Shape {
    /// The window is the same but for rounding.
    fn fits(&self, other: &Self) -> bool {
        let ([w, h], [x, y]) = (self.layout.size, other.layout.size);
        (w - x).abs() <= 1.0
            && (h - y).abs() <= 1.0
            && (self.layout.bar - other.layout.bar).abs() <= 1.0
    }

    fn is(&self, other: &Self) -> bool {
        let close = |i: usize| self.pixels[i].abs_diff(other.pixels[i]) <= 2;
        self.fits(other) && close(0) && close(1)
    }

    fn wall(&self, song: &Song) -> Wall {
        Wall::new(&self.layout, song.cover.ratio)
    }
}

struct PaintedWall {
    feed: Arc<Feed>,
    beat: Beat,
    easel: Easel,
    prepares: Prepares<Wall, Prepared>,
    course: Course,
    room: Room,
    /// Kept only for its memory.
    acts: Vec<Act>,
    /// The song that paints, and the last second heard in it.
    shown: Arc<Prepared>,
    at: f64,
    shape: Shape,
    /// Another shape, and since when.
    coming: Option<(Shape, Instant)>,
    /// The sheets are of an older shape, and the song is not yet prepared for this one.
    reshape: bool,
}

/// The size of a sheet and of the picture.
fn size(place: [u32; 2], layout: &Layout, shared: bool, quality: f32) -> [u32; 2] {
    let all = place[0] as f32 * place[1] as f32;
    let most = if shared { MOST.min(SHARED * all) } else { MOST };
    // The sleeve at full quality.
    let full = fit(place, most, 1.0)[0] as f32;
    let sleeve = (layout.sleeve.w * layout.sleeve.h).sqrt() * full / layout.size[0].max(1.0);
    let least = (LEAST / sleeve.max(1.0)).powi(2).min(1.0);
    fit(place, most, quality.max(least))
}

/// The share of the pixels that such a sheet has at full quality.
fn share(place: [u32; 2], layout: &Layout, shared: bool, pixels: [u32; 2]) -> f32 {
    let area = |[w, h]: [u32; 2]| w as f32 * h as f32;
    area(pixels) / area(size(place, layout, shared, 1.0))
}

/// The window in device pixels.
fn window(layout: &Layout) -> [u32; 2] {
    layout
        .size
        .map(|side| (side * layout.scale).round().max(1.0) as u32)
}

impl PaintedWall {
    /// Paints the wall's ground. This is a thread of its own.
    fn new(feed: Arc<Feed>, device: &wgpu::Device, queue: &wgpu::Queue) -> anyhow::Result<Self> {
        let mut easel = Easel::new(device)?;
        let inputs = feed.get();
        let layout = inputs.layout;
        let shared = easel.shared();
        let place = window(&layout);
        let shape = Shape {
            layout,
            pixels: size(place, &layout, shared, inputs.quality),
            quality: inputs.quality,
        };
        let mut prepares = Prepares::new(prepare);
        let shown = prepares.now(&inputs.song, &shape.wall(&inputs.song));
        let mut course = Course::new(shared, share(place, &layout, shared, shape.pixels));
        let mut acts = Vec::new();
        // The wall opens on its ground, and the song's paint comes in softly in the first pictures.
        // Without motion it opens painted.
        let mut at = 0.0;
        while course.moves() {
            if layout.still {
                at = inputs.clock.heard(feed.now()).max(0.0);
                if inputs.song.length > 0.0 {
                    at = at.min(inputs.song.length);
                }
            }
            let moment = Moment {
                song: &shown,
                at,
                dt: 1.0 / 60.0,
                playing: inputs.clock.playing,
                still: layout.still,
            };
            acts.clear();
            course.step(&moment, &mut acts);
            let mut encoder = device.create_command_encoder(&Default::default());
            easel.act(device, queue, &mut encoder, shape.pixels, &acts)?;
            queue.submit([encoder.finish()]);
            wait(device, queue)?;
        }
        acts.clear();
        Ok(Self {
            beat: Beat::new(&feed),
            feed,
            easel,
            prepares,
            course,
            room: Room::new(),
            acts,
            shown,
            at,
            shape,
            coming: None,
            reshape: false,
        })
    }

    /// Notices another window. True while one has not stood for long enough.
    fn settle(&mut self, inputs: &Inputs, pixels: [u32; 2], now: Instant) -> bool {
        let shape = Shape {
            layout: inputs.layout,
            pixels,
            quality: inputs.quality,
        };
        if shape.is(&self.shape) {
            self.shape.quality = shape.quality;
            self.coming = None;
            return false;
        }
        let since = match self.coming {
            Some((coming, since)) if coming.is(&shape) => since,
            _ => now,
        };
        self.coming = Some((shape, since));
        let step = shape.fits(&self.shape) && shape.quality != self.shape.quality;
        if !step && now.saturating_duration_since(since) < SETTLED {
            return true;
        }
        let shared = self.easel.shared();
        let part = share(window(&shape.layout), &shape.layout, shared, pixels);
        self.course.pixels(part);
        let area = |[w, h]: [u32; 2]| u64::from(w) * u64::from(h);
        if shape.fits(&self.shape) && area(shape.pixels) < area(self.shape.pixels) {
            // The layout stays the old one: the strokes were planned for it.
            (self.shape.pixels, self.shape.quality) = (shape.pixels, shape.quality);
            self.course.shrink();
        } else {
            self.shape = shape;
            self.reshape = true;
        }
        self.coming = None;
        false
    }
}

/// Until the card has done everything, and without the lock that a waiting `poll` would hold: the
/// window's thread needs it to show its pictures.
fn wait(device: &wgpu::Device, queue: &wgpu::Queue) -> anyhow::Result<()> {
    let done = Arc::new(AtomicBool::new(false));
    let told = done.clone();
    queue.on_submitted_work_done(move || told.store(true, SeqCst));
    while !device.poll(wgpu::PollType::Poll)?.is_queue_empty() && !done.load(SeqCst) {
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

impl Picture for PaintedWall {
    fn size(&self, place: [u32; 2]) -> [u32; 2] {
        let inputs = self.feed.get();
        size(place, &inputs.layout, self.easel.shared(), inputs.quality)
    }

    fn draw(&mut self, frame: &mut Frame<'_>) -> anyhow::Result<bool> {
        let Some(tick) = self.beat.next(&self.feed, frame.fresh) else {
            return Ok(false);
        };
        let Inputs {
            song,
            next,
            clock,
            layout,
            ..
        } = &*tick.inputs;
        let settling = self.settle(&tick.inputs, frame.size, tick.now);
        // Until a song is prepared the old wall stays and gets no paint. The worker's answer wakes
        // a resting feed.
        if let Some(ready) = self.prepares.get(&self.feed, song, &self.shape.wall(song)) {
            self.shown = ready;
            if std::mem::take(&mut self.reshape) {
                self.course.reshape();
            }
        }
        if let Some(next) = next {
            self.prepares.get(&self.feed, next, &self.shape.wall(next));
        }
        if self.shown.key == song.key {
            self.at = tick.at;
        }
        self.acts.clear();
        let moment = Moment {
            song: &self.shown,
            at: self.at,
            dt: tick.dt,
            playing: clock.playing,
            still: layout.still,
        };
        let view = self.course.step(&moment, &mut self.acts);
        self.easel.act(
            frame.device,
            frame.queue,
            frame.encoder,
            self.shape.pixels,
            &self.acts,
        )?;
        self.acts.clear();
        let moves = self.room.follow(&tick, view.calm, self.shown.floor);
        let glow = self.glow(layout, frame.size);
        self.easel.light(frame, &view, &glow)?;
        if !moves && !settling && !self.course.moves() && (!clock.playing || layout.still) {
            self.feed.rest(&tick);
        }
        Ok(true)
    }
}

impl PaintedWall {
    /// The room in pixels of the picture.
    fn glow(&self, layout: &Layout, size: [u32; 2]) -> Glow {
        let room = &self.room;
        let [x, y] = [0, 1].map(|i| size[i] as f32 / layout.size[i].max(1.0));
        let scaled = |r: Rect| Rect {
            x: r.x * x,
            y: r.y * y,
            w: r.w * x,
            h: r.h * y,
        };
        let sleeve = scaled(room.sleeve);
        Glow {
            sleeve,
            words: scaled(room.words),
            quiet: room.quiet,
            lamp: [room.lamp[0] * x, room.lamp[1] * y],
            unit: (sleeve.w * sleeve.h).sqrt().max(1.0),
            scale: x,
            calm: room.calm,
            swell: room.swell,
            glow: room.glow,
            foot: room.foot,
            bands: room.bands,
            skip: room.skip,
            there: room.there,
            floor: room.floor,
            cap: CAP,
        }
    }
}

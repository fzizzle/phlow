//! Counterpoint: behind the sleeve lie a pressing and three translucent sheets printed from the
//! record's own cover. They turn and shift with the parts of the song.

mod choose;
mod pose;
mod print;
#[cfg(test)]
mod tests;

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use phlow_live::{Build, FORMAT, Frame, Picture, wgpu};

use crate::colour::ease;
use crate::kit::{Image, Kit, Levels, Look as Drawing, Pass, Store, fit};
use crate::prepares::Prepares;
use crate::{Beat, Cover, Feed, Inputs, Place, Rect, Scene, Song, Space, Stand, Words};

use choose::{Look, choose, reduce};
use pose::{Heard, Pose, Sums};
use print::Print;

pub const SCENE: Scene = Scene {
    build,
    place,
    fade: Duration::ZERO,
    button: true,
    hand: false,
    picture: true,
    edge: false,
    above_100: 2,
};

/// Pixels of a picture. The softness of the edges and the grain belong to this size.
const MOST: f32 = 1.024e6;
/// The sheets glide to their places in so many seconds when the numbers of a song arrive.
const GLIDE: f32 = 1.2;
/// Points on each side of the cloud on the wall, and of the grain.
const SILK: u32 = 128;
const GRAIN: u32 = 512;

fn build(feed: Arc<Feed>) -> Arc<Build> {
    Arc::new(move |device, queue| Ok(Box::new(Counterpoint::new(feed.clone(), device, queue)?)))
}

fn place(space: &Space) -> Place {
    let [w, h] = space.size;
    let ratio = space.ratio;
    // A cover taller than it is wide keeps the height of a square one.
    let tall = ratio.min(1.0);
    let width = if w / h <= 0.75 {
        (0.66 * w).min(0.5 * h * tall)
    } else {
        let free = 0.85 * h - (h - space.bar) - 74.0;
        (0.59 * w).min(0.52 * h * tall).min(free * tall)
    };
    let width = width.max(1.0);
    let height = width / ratio;
    let title = (0.1 * w).min(0.0745 * h);
    let credit = (0.026 * h).min(0.0355 * w).clamp(14.0, 44.0);
    let gap = 0.0415 * h;
    // The sleeve and a line each of title and credit stand in the middle of what is free.
    let top = 0.066 * h;
    let all = height + gap + 1.04 * title + 0.014 * h + 1.3 * credit;
    let sleeve = Rect {
        x: (w - width) / 2.0,
        y: top + (space.bar - top - all) / 2.0,
        w: width,
        h: height,
    };
    let y = sleeve.y + sleeve.h + gap;
    let at = Rect {
        x: 0.03 * w,
        y,
        w: 0.94 * w,
        h: (space.bar - 8.0 - y).max(0.0),
    };
    let words = Words {
        at,
        stand: Stand::Top,
        centred: true,
        title,
        long: [(0.067 * w).min(0.0525 * h), (0.055 * w).min(0.044 * h)],
        credit,
        album: true,
        resting: false,
        artist: 1.0,
        swap: Duration::ZERO,
    };
    Place { sleeve, words }
}

/// What is worked out from a song before it is shown.
pub(crate) struct Prepared {
    pub song: Arc<Song>,
    pub look: Look,
    /// `None`: the song has no numbers, or not yet.
    pub sums: Option<Sums>,
}

/// The songs of a record have one cover, which is read once.
fn prepared(song: &Arc<Song>, _: &(), kept: &[Arc<Prepared>]) -> Prepared {
    let same = kept
        .iter()
        .find(|kept| Arc::ptr_eq(&kept.song.cover, &song.cover));
    let look = match same {
        Some(kept) => kept.look.clone(),
        None => {
            let (rgba, w, h) = reduce(picture(&song.cover));
            choose(&rgba, w, h)
        }
    };
    Prepared {
        song: song.clone(),
        look,
        sums: song.rows.as_ref().and_then(|rows| Sums::new(rows)),
    }
}

/// The cover, or one grey point for a cover without a picture.
fn picture(cover: &Cover) -> &Levels {
    static GREY: LazyLock<Levels> =
        LazyLock::new(|| Levels::new([1, 1], 4, &[0.5, 0.5, 0.5, 1.0], Store::Byte, false));
    cover.picture.as_ref().unwrap_or(&GREY)
}

struct Counterpoint {
    feed: Arc<Feed>,
    beat: Beat,
    kit: Kit,
    pass: Pass,
    silk: Image,
    grain: Image,
    prepares: Prepares<(), Prepared>,
    /// What is on the screen: this song, at this second, so.
    shown: Arc<Prepared>,
    at: f64,
    pose: Pose,
    /// How long the glide has been under way.
    glide: Option<f32>,
    /// The cover of the shown song.
    cover: Image,
    images: wgpu::BindGroup,
}

impl Counterpoint {
    fn new(feed: Arc<Feed>, device: &wgpu::Device, queue: &wgpu::Queue) -> anyhow::Result<Self> {
        let kit = Kit::new(device);
        let shader = kit.shader(include_str!("counterpoint/print.wgsl"))?;
        let pass = kit.pass(&Drawing {
            shader: &shader,
            vertex: "full",
            fragment: "print",
            images: 3,
            targets: &[FORMAT.into()],
            instances: None,
            strip: false,
        });
        let points = |side: u32, bytes: &[u8]| {
            let levels = Levels {
                size: [side; 2],
                format: wgpu::TextureFormat::R8Unorm,
                levels: vec![bytes.to_vec()],
            };
            kit.upload(queue, &levels)
        };
        let silk = points(SILK, include_bytes!("counterpoint/silk.bin"));
        let grain = points(GRAIN, include_bytes!("counterpoint/grain.bin"));

        let inputs = feed.get();
        let song = &inputs.song;
        let mut prepares = Prepares::new(prepared);
        let shown = prepares.now(song, &());
        let cover = kit.upload(queue, picture(&song.cover));
        let images = kit.images(&pass, &[&cover.view, &silk.view, &grain.view]);
        let beat = Beat::new(&feed);
        Ok(Self {
            feed,
            beat,
            kit,
            pass,
            silk,
            grain,
            prepares,
            shown,
            at: 0.0,
            pose: Pose::at(None, 0.0, 0.0, true),
            glide: None,
            cover,
            images,
        })
    }

    /// Puts another song on the screen, or the same one with news.
    fn show(&mut self, queue: &wgpu::Queue, next: Arc<Prepared>) {
        let (old, new) = (&self.shown.song, &next.song);
        let numbers = |song: &Song| song.rows.as_ref().map(Arc::as_ptr);
        if old.key != new.key {
            self.glide = None;
        } else if numbers(old) != numbers(new) || old.length != new.length {
            self.glide = Some(0.0);
        }
        if !Arc::ptr_eq(&old.cover, &new.cover) {
            self.cover = self.kit.upload(queue, picture(&new.cover));
            let views = [&self.cover.view, &self.silk.view, &self.grain.view];
            self.images = self.kit.images(&self.pass, &views);
        }
        self.shown = next;
    }

    /// Where everything is now. A glide goes on from what was shown last, so that it never jumps
    /// while the song runs on.
    fn follow(&mut self, dt: f32, still: bool) {
        let Prepared { song, sums, .. } = &*self.shown;
        let heard = song.rows.as_ref().zip(sums.as_ref());
        let heard = heard.map(|(rows, sums)| Heard { rows, sums });
        let goal = Pose::at(heard, self.at, song.length, still);
        if still {
            self.glide = None;
        }
        let Some(since) = self.glide else {
            self.pose = goal;
            return;
        };
        let (before, now) = (ease(since / GLIDE), ease((since + dt) / GLIDE));
        let part = f64::from((now - before) / (1.0 - before));
        self.pose = self.pose.toward(&goal, part);
        self.glide = (now < 1.0).then_some(since + dt);
    }
}

impl Picture for Counterpoint {
    fn size(&self, place: [u32; 2]) -> [u32; 2] {
        fit(place, MOST, self.feed.get().quality)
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
        // Until a song is prepared the old one stays. The worker's answer wakes a resting feed.
        if let Some(ready) = self.prepares.get(&self.feed, song, &())
            && !Arc::ptr_eq(&ready.song, &self.shown.song)
        {
            self.show(frame.queue, ready);
        }
        if let Some(next) = next {
            self.prepares.get(&self.feed, next, &());
        }
        if self.shown.song.key == song.key {
            // A seek is a clean cut, also in a glide.
            if (tick.at - self.at).abs() > f64::from(GLIDE) {
                self.glide = None;
            }
            self.at = tick.at;
        }
        self.follow(tick.dt, layout.still);

        let print = Print::new(
            &self.pose,
            &self.shown.look,
            layout,
            frame.size,
            [self.cover.texture.width(), self.cover.texture.height()],
        );
        let numbers = print.numbers();
        debug_assert!(numbers.iter().all(|v| v.is_finite()), "{numbers:?}");
        self.kit.begin();
        let uniforms = self.kit.uniforms(frame.queue, &numbers)?;
        let mut pass = frame
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("counterpoint"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: frame.target,
                    resolve_target: None,
                    ops: wgpu::Operations::default(),
                    depth_slice: None,
                })],
                ..Default::default()
            });
        self.kit.set(&mut pass, &self.pass, uniforms, &self.images);
        pass.draw(0..3, 0..1);
        drop(pass);

        if (!clock.playing || layout.still) && self.glide.is_none() {
            self.feed.rest(&tick);
        }
        Ok(true)
    }
}

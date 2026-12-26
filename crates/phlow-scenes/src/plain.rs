//! The smallest scene, for the tests and the first measurement: a plain ground in the colour of
//! the cover, and a soft band that goes along with the song and flashes on its hits.

use std::sync::Arc;
use std::time::Duration;

use phlow_audio::Row;
use phlow_live::{Build, FORMAT, Frame, Picture, wgpu};

use crate::colour::{Lab, encode, linear};
use crate::kit::{Kit, Levels, Look, Pass, Store, fit};
use crate::{Beat, Feed, Inputs, Place, Rect, Scene, Space, Stand, Words};

pub const PLAIN: Scene = Scene {
    build,
    place,
    fade: Duration::from_millis(400),
    button: true,
    hand: true,
    picture: false,
    edge: false,
    above_100: 2,
};

/// Pixels of a picture at most.
const MOST: f32 = 4.1e6;
/// Points on each side of the grain.
const GRAIN: u32 = 128;

fn build(feed: Arc<Feed>) -> Arc<Build> {
    Arc::new(move |device, queue| Ok(Box::new(Plain::new(feed.clone(), device, queue)?)))
}

fn place(space: &Space) -> Place {
    /// Around the words.
    const GAP: f32 = 20.0;
    const TITLE: f32 = 28.0;
    let [width, _] = space.size;
    let side = width.min(space.bar) * 0.56;
    let (w, h) = (side * space.ratio.min(1.0), side / space.ratio.max(1.0));
    let sleeve = Rect {
        x: (width - w) / 2.0,
        y: (space.bar - h) / 2.0,
        w,
        h,
    };
    let y = sleeve.y + sleeve.h + GAP;
    let at = Rect {
        x: GAP,
        y,
        w: (width - 2.0 * GAP).max(0.0),
        h: (space.bar - GAP - y).max(0.0),
    };
    let words = Words {
        at,
        stand: Stand::Top,
        centred: true,
        title: TITLE,
        long: [TITLE; 2],
        credit: 15.0,
        album: false,
        resting: false,
        artist: 0.78,
        swap: Duration::ZERO,
    };
    Place { sleeve, words }
}

struct Plain {
    feed: Arc<Feed>,
    beat: Beat,
    kit: Kit,
    pass: Pass,
    images: wgpu::BindGroup,
}

impl Plain {
    fn new(feed: Arc<Feed>, device: &wgpu::Device, queue: &wgpu::Queue) -> anyhow::Result<Self> {
        let kit = Kit::new(device);
        let shader = kit.shader(include_str!("plain.wgsl"))?;
        let pass = kit.pass(&Look {
            shader: &shader,
            vertex: "full",
            fragment: "plain",
            images: 1,
            targets: &[FORMAT.into()],
            instances: None,
            strip: false,
        });
        // The dice of the approved lake.
        let mut dice = 7u64;
        let grain: Vec<f32> = (0..GRAIN * GRAIN)
            .map(|_| {
                dice = dice * 16_807 % 2_147_483_647;
                dice as f32 / 2_147_483_647.0
            })
            .collect();
        let grain = kit.upload(
            queue,
            &Levels::new([GRAIN; 2], 1, &grain, Store::Byte, false),
        );
        let images = kit.images(&pass, &[&grain.view]);
        let beat = Beat::new(&feed);
        Ok(Self {
            feed,
            beat,
            kit,
            pass,
            images,
        })
    }
}

/// The mean of the cover at this lightness, ready for the screen.
fn tone(grid: &[Lab], light: f32) -> [f32; 4] {
    let mean = |c: usize| grid.iter().map(|lab| lab[c]).sum::<f32>() / grid.len().max(1) as f32;
    let [r, g, b] = linear([light, mean(1), mean(2)]).map(|v| encode(v.clamp(0.0, 1.0)));
    [r, g, b, 1.0]
}

impl Picture for Plain {
    fn size(&self, place: [u32; 2]) -> [u32; 2] {
        fit(place, MOST, self.feed.get().quality)
    }

    fn draw(&mut self, frame: &mut Frame<'_>) -> anyhow::Result<bool> {
        let Some(tick) = self.beat.next(&self.feed, frame.fresh) else {
            return Ok(false);
        };
        let Inputs {
            song,
            clock,
            layout,
            ..
        } = &*tick.inputs;
        let onset = song
            .rows
            .as_ref()
            .map_or(0.0, |rows| rows.at(Row::Onset, tick.at));
        let along = if song.length > 0.0 {
            (tick.at / song.length) as f32
        } else {
            0.0
        };
        let (ground, light) = (tone(&song.cover.grid, 0.22), tone(&song.cover.grid, 0.62));
        let band = [along, 0.06, 0.3 + 0.7 * onset, frame.size[0] as f32];

        self.kit.begin();
        let uniforms = self
            .kit
            .uniforms(frame.queue, &[ground, light, band].concat())?;
        let mut pass = frame
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("plain"),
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

        if !clock.playing || layout.still {
            self.feed.rest(&tick);
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sleeve_stands_in_the_middle() {
        for size in [[320.0, 400.0], [420.0, 880.0], [1600.0, 1000.0]] {
            for ratio in [0.25, 1.0, 4.0] {
                let bar = size[1] - 90.0;
                let Place { sleeve, words } = place(&Space { size, bar, ratio });
                assert!((sleeve.w.max(sleeve.h) - size[0].min(bar) * 0.56).abs() < 0.01);
                assert!((sleeve.w / sleeve.h - ratio).abs() < 0.01);
                assert!((sleeve.x * 2.0 + sleeve.w - size[0]).abs() < 0.01);
                assert!((sleeve.y * 2.0 + sleeve.h - bar).abs() < 0.01);
                assert!(words.at.y > sleeve.y + sleeve.h && words.at.y + words.at.h < bar);
            }
        }
    }
}

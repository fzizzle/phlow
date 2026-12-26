//! The drawing tools and the plain scene, on a real device and without a window.

use crate::common;

use common::{Bench, Card, inputs, rows, song};
use phlow_live::{FORMAT, wgpu};
use phlow_scenes::kit::{Image, Kit, Levels, Look, Pass, Store, fit};
use phlow_scenes::{Clock, Cover, Inputs, Layout, PLAIN, Rect};
use std::time::Duration;

#[test]
fn it_draws_at_most_so_much() {
    assert_eq!(fit([3840, 2160], 4.1e6, 1.0), [2699, 1518]);
    assert_eq!(fit([1200, 800], 4.1e6, 1.0), [1200, 800]);
    assert_eq!(fit([1920, 1200], 4.1e6, 0.6), [1487, 929]);
    assert_eq!(fit([0, 3], 4.1e6, 0.1), [1, 1]);
}

/// Runs one pass over a target, or over a part of it.
fn paint(card: &Card, target: &Image, draws: impl FnOnce(&mut wgpu::RenderPass)) {
    let mut encoder = card.device.create_command_encoder(&Default::default());
    let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &target.view,
            resolve_target: None,
            ops: wgpu::Operations::default(),
            depth_slice: None,
        })],
        ..Default::default()
    });
    draws(&mut rp);
    drop(rp);
    card.queue.submit([encoder.finish()]);
}

fn pass(kit: &Kit, source: &str, images: usize, target: wgpu::TextureFormat) -> Pass {
    let shader = kit.shader(source).unwrap();
    kit.pass(&Look {
        shader: &shader,
        vertex: "full",
        fragment: "fs",
        images,
        targets: &[target.into()],
        instances: None,
        strip: false,
    })
}

#[test]
fn one_pass_twice_keeps_both_values() {
    let card = Card::open();
    let mut kit = Kit::new(&card.device);
    let source = "@group(0) @binding(0) var<uniform> colour: vec4f;
        @fragment fn fs() -> @location(0) vec4f { return colour; }";
    let pass = pass(&kit, source, 0, FORMAT);
    let images = kit.images(&pass, &[]);
    let target = kit.target([8, 4], FORMAT);
    kit.begin();
    let red = kit.uniforms(&card.queue, &[1.0, 0.0, 0.0, 1.0]).unwrap();
    let blue = kit.uniforms(&card.queue, &[0.0, 0.0, 1.0, 1.0]).unwrap();
    paint(&card, &target, |rp| {
        for (x, uniforms) in [(0.0, red), (4.0, blue)] {
            rp.set_viewport(x, 0.0, 4.0, 4.0, 0.0, 1.0);
            kit.set(rp, &pass, uniforms, &images);
            rp.draw(0..3, 0..1);
        }
    });
    let bytes = card.read(&target.texture);
    for (i, pixel) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let known = [[255, 0, 0, 255], [0, 0, 255, 255]][i % 8 / 4];
        assert_eq!(*pixel, known, "pixel {i}");
    }

    kit.begin();
    assert!(kit.uniforms(&card.queue, &[0.0; 129]).is_err());
    for _ in 0..64 {
        kit.uniforms(&card.queue, &[0.0; 128]).unwrap();
    }
    assert!(kit.uniforms(&card.queue, &[0.0]).is_err());
}

#[test]
fn a_broken_shader_says_what_is_wrong() {
    let card = Card::open();
    let error = Kit::new(&card.device)
        .shader("@fragment fn fs() { let a = nowhere; }")
        .err()
        .unwrap();
    assert!(error.to_string().contains("nowhere"), "{error}");
}

/// Back from 16 bits, for numbers that are not tiny.
fn whole(bytes: &[u8]) -> f32 {
    let bits = u16::from_le_bytes(bytes.try_into().unwrap());
    let size = f32::from_bits((u32::from(bits & 0x7FFF) << 13) + (112 << 23));
    if bits & 0x8000 != 0 { -size } else { size }
}

#[test]
fn floats_and_mips_arrive() {
    let card = Card::open();
    let mut kit = Kit::new(&card.device);
    let source = "struct Where { at: vec4f, which: vec4f }
        @group(0) @binding(0) var<uniform> look: Where;
        @group(1) @binding(0) var image: texture_2d<f32>;
        @fragment fn fs() -> @location(0) vec4f {
            if look.which.x == 1.0 { return textureSampleLevel(image, clamped, look.at.xy, look.at.z); }
            if look.which.x == 2.0 { return textureSampleLevel(image, repeated, look.at.xy, look.at.z); }
            return textureSampleLevel(image, nearest, look.at.xy, look.at.z);
        }";
    let format = wgpu::TextureFormat::Rgba16Float;
    let pass = pass(&kit, source, 1, format);
    let texel = |x: usize, y: usize| {
        [
            x as f32 * 0.7 + 0.1,
            y as f32 * -0.5 - 0.1,
            (x * y) as f32 * 0.3 + 0.2,
            1.0,
        ]
    };
    let values: Vec<f32> = (0..4)
        .flat_map(|y| (0..4).flat_map(move |x| texel(x, y)))
        .collect();
    let image = kit.upload(
        &card.queue,
        &Levels::new([4, 4], 4, &values, Store::Half, true),
    );
    let images = kit.images(&pass, &[&image.view]);
    let mean = |cells: &[(usize, usize)]| {
        [0, 1, 2, 3]
            .map(|c| cells.iter().map(|&(x, y)| texel(x, y)[c]).sum::<f32>() / cells.len() as f32)
    };
    let all: Vec<_> = (0..16).map(|i| (i % 4, i / 4)).collect();
    let (one, two) = (mean(&[(0, 0), (1, 0), (0, 1), (1, 1)]), mean(&all));
    let between = [0, 1, 2, 3].map(|c| (one[c] + two[c]) / 2.0);
    let mut look = |sampler: f32, at: [f32; 2], level: f32| -> [f32; 4] {
        let target = kit.target([1, 1], format);
        kit.begin();
        let uniforms = kit
            .uniforms(
                &card.queue,
                &[at[0], at[1], level, 0.0, sampler, 0.0, 0.0, 0.0],
            )
            .unwrap();
        paint(&card, &target, |rp| {
            kit.set(rp, &pass, uniforms, &images);
            rp.draw(0..3, 0..1);
        });
        let bytes = card.read(&target.texture);
        [0, 1, 2, 3].map(|c| whole(&bytes[c * 2..][..2]))
    };
    let mut check = |sampler: f32, at: [f32; 2], level: f32, known: [f32; 4]| {
        let seen = look(sampler, at, level);
        let close = seen.iter().zip(known).all(|(a, b)| (a - b).abs() < 0.002);
        assert!(
            close,
            "sampler {sampler} at {at:?}, level {level}: {seen:?} is not {known:?}"
        );
    };
    for sampler in [1.0, 2.0] {
        check(sampler, [0.5, 0.5], 2.0, two);
        check(sampler, [0.25, 0.25], 1.5, between);
    }
    // Over the edge: the first stays, the second goes on at the other side.
    check(1.0, [0.0, 0.0], 0.0, texel(0, 0));
    check(
        2.0,
        [0.0, 0.0],
        0.0,
        mean(&[(0, 0), (3, 0), (0, 3), (3, 3)]),
    );
    check(3.0, [1.2, 0.1], 0.0, texel(0, 0));
}

/// A song of 8 s with a beat each half second, on a red record.
fn beat() -> Inputs {
    let sound = |t: f64| {
        (0.8 * (t * 50.0 * std::f64::consts::TAU).sin() * (-12.0 * (t % 0.5)).exp()) as f32
    };
    inputs(
        song(1, Cover::plain([200, 40, 30]), Some(rows(8.0, sound)), 8.0),
        [480.0, 300.0],
    )
}

#[test]
fn the_plain_scene_moves_and_rests() {
    let inputs = beat();
    let Clock { at: start, .. } = inputs.clock;
    let mut bench = Bench::new(&PLAIN, inputs.clone(), [480, 300]);
    bench.feed.hold(start);
    let mut brightest = |seconds: f64| {
        bench.feed.hold(start + Duration::from_secs_f64(seconds));
        assert!(bench.draw());
        let pixels = bench.pixels();
        let column = |x: usize| {
            (0..300)
                .map(|y| u32::from(pixels[y * 480 + x][0]))
                .sum::<u32>()
        };
        ((0..480).max_by_key(|&x| column(x)).unwrap(), pixels)
    };
    let ((one, first), (three, second)) = (brightest(1.0), brightest(3.0));
    assert!(
        one.abs_diff(60) < 12 && three.abs_diff(180) < 12,
        "the band is at {one} and {three}"
    );
    assert!(first != second);
    // Red like the record, and not black.
    let [r, g, b, a] = first[479];
    assert!(
        r > 40 && r > g + 20 && r > b + 20 && a == 255,
        "{:?}",
        first[479]
    );

    let now = bench.feed.now();
    let clock = Clock {
        position: 3.0,
        at: now,
        playing: false,
    };
    assert!(bench.feed.set(Inputs {
        clock,
        ..inputs.clone()
    }));
    bench.feed.hold(now + Duration::from_millis(17));
    assert!(bench.draw());
    assert!(!bench.feed.busy());
    bench.feed.hold(now + Duration::from_secs(1));
    assert!(!bench.draw());

    // A smaller picture in the same place is a new one, also at rest.
    bench.feed.set(Inputs {
        clock,
        quality: 0.25,
        ..inputs.clone()
    });
    assert!(bench.draw());
    assert_eq!(bench.size(), [240, 150]);
    let still = Layout {
        still: true,
        ..inputs.layout
    };
    bench.feed.set(Inputs {
        layout: still,
        ..inputs
    });
    bench.run(0.1);
    assert!(!bench.feed.busy());
}

#[test]
fn the_bench_measures_light() {
    let inputs = beat();
    let start = inputs.clock.at;
    let mut bench = Bench::new(&PLAIN, inputs, [960, 600]);
    bench.feed.hold(start);
    bench.run(4.0);
    assert_eq!(bench.feed.now(), start + Duration::from_secs(4));
    let (dark, bright) = bench.range(Rect {
        x: 0.0,
        y: 0.0,
        w: 480.0,
        h: 300.0,
    });
    let (_, away) = bench.range(Rect {
        x: 0.0,
        y: 10.0,
        w: 60.0,
        h: 40.0,
    });
    assert!(dark > 0.005 && dark < 0.03, "{dark}");
    assert!(bright > dark * 3.0, "{bright}");
    assert!((away - dark).abs() < 0.005, "{away}");
}

#[test]
fn the_shaders_become_metal() {
    use naga::{back::msl, valid};
    let kit = include_str!("../src/kit.wgsl");
    let water = phlow_scenes::still_water::shader();
    for (name, wgsl) in [
        ("plain", include_str!("../src/plain.wgsl")),
        (
            "counterpoint",
            include_str!("../src/counterpoint/print.wgsl"),
        ),
        ("water", water.as_str()),
    ] {
        let module = naga::front::wgsl::parse_str(&format!("{kit}{wgsl}"))
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let mut validator =
            valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::empty());
        let info = validator
            .validate(&module)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let options = msl::Options {
            lang_version: (2, 4),
            ..Default::default()
        };
        let (text, translated) = msl::write_string(&module, &info, &options, &Default::default())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        for entry in translated.entry_point_names {
            assert!(text.contains(&entry.unwrap_or_else(|error| panic!("{name}: {error}"))));
        }
    }
}

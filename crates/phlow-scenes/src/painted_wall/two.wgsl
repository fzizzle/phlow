// A wall, and the one that takes over. `u.change` stands in the block of the shader below: how
// far it has, whether behind a blade, and the clocks of both.
@group(1) @binding(0) var live_colour: texture_2d<f32>;
@group(1) @binding(1) var live_height: texture_2d<f32>;
@group(1) @binding(2) var live_mark: texture_2d<f32>;
@group(1) @binding(3) var next_colour: texture_2d<f32>;
@group(1) @binding(4) var next_height: texture_2d<f32>;
@group(1) @binding(5) var next_mark: texture_2d<f32>;

// How far the edge of the blade is past this place, in widths of the wall.
fn blade(at: vec2f) -> f32 {
    let up = 1.0 - at.y;
    return u.change.x * 1.36 - 0.18 + 0.10 * (up - 0.5)
        + 0.008 * (noise(vec2f(up * 9.0, 3.0)) - 0.5) - at.x;
}

// The share of the next wall, and how close the blade is.
fn taken(at: vec2f) -> vec2f {
    let go = u.change.x;
    if u.change.y > 0.5 {
        let x = blade(at);
        let near = exp(-abs(x - 0.002) * 150.0) * step(-0.02, x);
        return vec2f(
            smoothstep(-0.0015, 0.0015, x),
            near * smoothstep(0.0, 0.05, go) * (1.0 - smoothstep(0.95, 1.0, go)),
        );
    }
    let p = vec2f(at.x, 1.0 - at.y);
    let n = noise(p * vec2f(7.0, 5.0)) * 0.6 + noise(p * vec2f(19.0, 13.0)) * 0.4;
    return vec2f(smoothstep(n - 0.22, n + 0.22, go * 1.44 - 0.22), 0.0);
}

// The blade pushes a ridge of paint before it.
fn ridge(at: vec2f, near: f32) -> f32 {
    return near * (0.35 + 0.5 * noise(vec2f(at.x, 1.0 - at.y) * vec2f(60.0, 34.0)));
}

// Height, band and the age of the paint in seconds.
fn body_of(height: texture_2d<f32>, mark: texture_2d<f32>, clock: f32, at: vec2f) -> vec3f {
    let m = textureSampleLevel(mark, clamped, at, 0.0);
    return vec3f(textureSampleLevel(height, clamped, at, 0.0).r, m.g, clock - m.r);
}

fn both_colours(at: vec2f, share: f32) -> vec3f {
    return mix(
        textureSampleLevel(live_colour, clamped, at, 0.0).rgb,
        textureSampleLevel(next_colour, clamped, at, 0.0).rgb,
        share,
    );
}

fn both_bodies(at: vec2f, share: vec2f) -> vec3f {
    let a = body_of(live_height, live_mark, u.change.z, at);
    let b = body_of(next_height, next_mark, u.change.w, at);
    let h = select(b, a, share.x < 0.5);
    return vec3f(mix(a.x, b.x, share.x) + ridge(at, share.y), h.yz);
}

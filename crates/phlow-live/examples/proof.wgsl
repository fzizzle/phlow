// A slow gradient through 256 steps of one channel, with a dither that hides the steps.
struct Now { seconds: f32, a: f32, b: f32, c: f32 }
@group(0) @binding(0) var<uniform> now: Now;

struct Varying { @builtin(position) at: vec4f, @location(0) uv: vec2f }

@vertex fn vs(@builtin(vertex_index) i: u32) -> Varying {
    let p = vec2f(f32(i & 1u), f32(i >> 1u)) * 2.0;
    return Varying(vec4f(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0), p);
}

@fragment fn fs(in: Varying) -> @location(0) vec4f {
    let drift = 0.15 * sin(now.seconds * 0.7 + in.uv.x * 2.5);
    let t = clamp(in.uv.y + drift, 0.0, 1.0);
    let sway = 0.5 + 0.5 * sin(now.seconds * 0.4 + in.uv.x * 3.0);
    let colour = vec3f(0.10 + 0.35 * t * sway, 0.12 + 0.30 * t, 1.0 - t * 0.999);
    let grain = fract(52.9829189 * fract(dot(floor(in.at.xy), vec2f(0.06711056, 0.00583715)))) - 0.5;
    return vec4f(colour + grain / 255.0, 1.0);
}

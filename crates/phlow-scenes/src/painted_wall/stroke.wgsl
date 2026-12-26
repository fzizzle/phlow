// One stroke, or what is new of it between two seconds of the song.
struct Lay {
    // Units of the wall to clip space: scale, middle.
    view: vec4f,
    // From, to, whether the strip is held to what can change, and how softly a stroke starts and
    // ends.
    span: vec4f,
}
@group(0) @binding(0) var<uniform> u: Lay;

struct Stroke {
    @location(0) ends: vec4f,
    // Bend, width, dry, body.
    @location(1) shape: vec4f,
    // Colour and band.
    @location(2) first: vec4f,
    // Colour and seed.
    @location(3) second: vec4f,
    // Start, seconds, knife, veil.
    @location(4) time: vec4f,
}

struct Strip {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat, either) shape: vec4f,
    @location(2) @interpolate(flat, either) first: vec4f,
    @location(3) @interpolate(flat, either) second: vec4f,
    // The shares that were down and that will be, the start, the length.
    @location(4) @interpolate(flat, either) time: vec4f,
    @location(5) @interpolate(flat, either) hand: vec4f,
}

const STEPS = 20.0;
const SOFT = 0.75;

@vertex fn strip(@builtin(vertex_index) i: u32, stroke: Stroke) -> Strip {
    let a = stroke.ends.xy;
    let c = stroke.ends.zw;
    let shape = stroke.shape;
    let along = c - a;
    let len = length(along);
    let even = clamp((u.span.xy - stroke.time.x) / stroke.time.y, vec2f(0.0), vec2f(1.0));
    // Slower at its start and end, so that no stroke begins or stops with a jolt.
    let down = mix(even, even * even * (3.0 - 2.0 * even), u.span.w);

    var k = f32(i >> 1u) / STEPS;
    let side = f32(i & 1u) * 2.0 - 1.0;
    let m0 = 0.05 / len;
    let y = 1.0 + 0.028 / shape.y;
    if u.span.z > 0.5 {
        // The front of the paint is this wide at most: see `go` below. Whole steps of the strip,
        // so that the triangles that are left are the same ones.
        let lo = 1.87 * down.x - 0.87 - 0.042 * (y * y - 0.5) / len;
        let hi = 1.87 * down.y + 0.04 / len;
        let from_ = floor(STEPS * (lo + m0) / (1.0 + 2.0 * m0)) / STEPS;
        let to_ = ceil(STEPS * (hi + m0) / (1.0 + 2.0 * m0)) / STEPS;
        k = max(k, select(from_, 0.0, lo <= 0.0));
        k = min(k, select(to_, 1.0, hi >= 1.0));
    }
    let t = k * (1.0 + 2.0 * m0) - m0;
    let m = (a + c) * 0.5 + vec2f(-along.y, along.x) / len * shape.x * len;
    let g = normalize(mix(m - a, c - m, t));
    var p = mix(mix(a, m, t), mix(m, c, t), t);
    p += vec2f(-g.y, g.x) * side * (shape.y * 0.5 + 0.014);

    var out: Strip;
    out.position = vec4f((p * u.view.xy + u.view.zw) * vec2f(1.0, -1.0), 0.0, 1.0);
    if down.y <= down.x {
        out.position = vec4f(2.0, 2.0, 2.0, 1.0);
    }
    out.uv = vec2f(t, side * y);
    out.shape = shape;
    out.first = stroke.first;
    out.second = stroke.second;
    out.time = vec4f(down, stroke.time.x, len);
    out.hand = vec4f(stroke.time.zw, 0.0, 0.0);
    return out;
}

// The alpha of each is its share of the paint, also where the texture keeps none.
struct Paint {
    @location(0) colour: vec4f,
    @location(1) height: vec4f,
    // Time, band.
    @location(2) mark: vec4f,
}

@fragment fn paint(in: Strip) -> Paint {
    let seed = in.second.a;
    let dry = in.shape.z;
    let thick = in.shape.w;
    let width = in.shape.y;
    let len = in.time.w;
    let knife = in.hand.x;
    let t = in.uv.x + (0.020 + 0.022 * fract(seed * 7.3)) * (in.uv.y * in.uv.y - 0.5) / len;
    let along = t * len;
    let v = in.uv.y + 0.12 * (noise(vec2f(along * 3.0, seed)) - 0.5);
    // The same bristles whatever the width of the brush.
    var x = v * width;
    x += 0.012 * (noise(vec2f(along * 4.0 + seed, v * 2.0)) - 0.5);
    let broad = noise(vec2f(x * 26.0 + seed * 7.0, along * 1.3 + seed));
    let hair = noise(vec2f(x * 64.0 + seed * 5.0, along * 2.2));
    let fine = noise(vec2f(x * 150.0 + seed * 3.0, along * 5.0));

    // The paint wells up along the stroke. Only what is missing since the last time is added, so
    // nothing is drawn twice.
    let ragged = (broad * 0.35 + hair * 0.4 + fine * 0.25 - 0.5) * (1.0 - 0.35 * knife);
    let head = clamp(t, 0.0, 1.0) + ragged * 0.12;
    var go = clamp((in.time.xy * (1.0 + SOFT + 0.12) - 0.06 - head) / SOFT, vec2f(0.0), vec2f(1.0));
    go = go * go * (3.0 - 2.0 * go);
    if in.time.y >= 1.0 {
        go.y = 1.0;
    }
    if in.time.x <= 0.0 {
        go.x = 0.0;
    }
    if go.y - go.x <= 0.0 {
        discard;
    }

    let clump = noise(vec2f(x * 9.0 + seed, along * 1.8 + seed * 2.0));
    let tooth = noise(vec2f(x * 120.0, along * 38.0) + seed) * 0.55
        + noise(vec2f(x * 46.0, along * 15.0) + seed) * 0.45;
    let rim = 0.02 / width;
    let edge = (1.0 - abs(v)) + (hair - 0.5) * rim * 1.3 + (fine - 0.5) * rim * 0.6;
    let ends = smoothstep(-0.010, 0.014, t * len + ragged * 0.026 + 0.012 * (clump - 0.5))
        * smoothstep(-0.02, 0.02, (1.0 - t) * len - ragged * 0.11 * (0.4 + dry));
    let load = 1.0 - dry * smoothstep(0.2, 1.1, t);
    let gap = mix(1.0 - broad * 0.3 - hair * 0.45 - fine * 0.25, tooth, knife * 0.42);
    let cover = smoothstep(0.0, rim * 0.8, edge) * ends
        * smoothstep(-0.10, 0.10, load * 1.15 - gap * mix(0.9, 1.02, dry));
    if cover < 0.004 {
        discard;
    }

    let lump = noise(vec2f(x * 13.0, along * 11.0) + seed);
    let comb = smoothstep(0.25, 0.8, noise(vec2f(x * 7.0 + seed * 4.0, along * 2.7)))
        * (1.0 - 0.55 * knife);
    let lip = (1.0 - smoothstep(rim * 1.3, rim * 4.5, edge)) * (1.0 + 0.8 * knife);
    let front = exp(-abs(1.0 - t - 0.01 / len) * len * 42.0);
    let begin = exp(-abs(t) * len * 34.0);
    let height = thick
        * (0.38
            + comb * (0.20 * (broad - 0.5) + 0.34 * (hair - 0.5) + 0.16 * (fine - 0.5))
            + 0.34 * (lump - 0.5) * mix(0.6, 1.15, knife)
            + 0.16 * knife * (clump - 0.5)
            + 0.22 * lip * clump
            + 0.42 * front * clump
            + 0.14 * begin * broad)
        * mix(0.55, 1.0, load);
    var c = mix(
        in.first.rgb,
        in.second.rgb,
        smoothstep(0.32, 0.70, clump + 0.30 * (broad - 0.5) + 0.16 * (hair - 0.5) * (1.0 - knife)),
    );
    c *= 1.0 + 0.10 * (fine - 0.5) * comb + 0.10 * (broad - 0.5)
        + 0.16 * knife * (noise(vec2f(x * 5.0 + seed, along * 2.4)) - 0.5);
    // Wet on wet: towards its end the stroke has taken up some of what was there.
    let own = mix(1.0, 0.62, smoothstep(0.35, 1.0, t) * (1.0 - smoothstep(0.3, 0.7, broad)))
        * in.hand.y;
    let a = vec2f(cover * own, cover);
    let add = clamp((go.y - go.x) * a / max(1.0 - go.x * a, vec2f(1e-4)), vec2f(0.0), vec2f(1.0));
    return Paint(
        vec4f(c, add.x),
        vec4f(height, 0.0, 0.0, add.y),
        vec4f(in.time.z, in.first.a, 0.0, add.y),
    );
}

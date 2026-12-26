// The painting, lit by one lamp. Every stroke answers to the sound that laid it. Places are
// pixels of the target, from the top.
struct Light {
    // Middle and half size.
    sleeve: vec4f,
    // The same. The half size is 0 where there are no words.
    words: vec4f,
    // Place, height, and the unit of the wall in pixels.
    lamp: vec4f,
    change: vec4f,
    // One pixel of either sheet, as a share of it.
    px: vec4f,
    // Size of the target, relief, how much the wall answers.
    size: vec4f,
    // Glow, foot, how much of the sleeve is there for its shadow (2: all of it, and what it hides
    // is left out), how dark it is under the words.
    room: vec4f,
    // The darkest the wall may be, and the brightest under the words.
    ends: vec4f,
    // The last two numbers are the half size of the letters' own box.
    bands: array<vec4f, 2>,
}
@group(0) @binding(0) var<uniform> u: Light;

const TINT = vec3f(1.0, 0.93, 0.84);

// The band at this place of the six: its two neighbours, by how near each is. No index is
// taken from the paint, which costs a card more.
fn heard(at: f32) -> f32 {
    let x = clamp(at, 0.0, 1.0) * 4.999;
    let low = max(vec4f(0.0), 1.0 - abs(vec4f(x) - vec4f(0.0, 1.0, 2.0, 3.0)));
    let high = max(vec2f(0.0), 1.0 - abs(vec2f(x) - vec2f(4.0, 5.0)));
    return dot(u.bands[0], low) + dot(u.bands[1].xy, high);
}

fn bright(c: vec3f) -> f32 {
    return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

// What the light needs to know of the paint at one place.
struct Seen {
    colour: vec3f,
    body: vec3f,
    slope: vec2f,
    // The height a little way towards the lamp.
    beside: f32,
}

fn hidden(f: vec2f) -> bool {
    let q = abs(f - u.sleeve.xy) - u.sleeve.zw;
    return u.room.z > 1.5 && max(q.x, q.y) < -3.0;
}

// Towards the lamp, in units of the wall.
fn towards(f: vec2f) -> vec3f {
    return vec3f((u.lamp.xy - f) / u.lamp.w, u.lamp.z);
}

fn shift(f: vec2f) -> vec2f {
    let to = towards(f);
    return to.xy / length(to) * 0.013 * u.lamp.w / u.size.xy;
}

fn height(sheet: texture_2d<f32>, at: vec2f) -> f32 {
    return textureSampleLevel(sheet, clamped, at, 0.0).r;
}

fn alone(
    colour: texture_2d<f32>,
    heights: texture_2d<f32>,
    mark: texture_2d<f32>,
    px: vec2f,
    clock: f32,
    at: vec2f,
    side: vec2f,
) -> Seen {
    let e = px * 1.25;
    var seen: Seen;
    seen.colour = textureSampleLevel(colour, clamped, at, 0.0).rgb;
    seen.body = body_of(heights, mark, clock, at);
    seen.slope = vec2f(
        height(heights, at + vec2f(e.x, 0.0)) - height(heights, at - vec2f(e.x, 0.0)),
        height(heights, at + vec2f(0.0, e.y)) - height(heights, at - vec2f(0.0, e.y)),
    );
    seen.beside = height(heights, at + side);
    return seen;
}

// The height of both walls at a place near `at`, which lies `by` pixels of each sheet away.
fn both_heights(at: vec2f, by: vec2f) -> f32 {
    let wide = max(u.px.xy, u.px.zw);
    let share = taken(at + by * wide);
    return mix(height(live_height, at + by * u.px.xy), height(next_height, at + by * u.px.zw), share.x)
        + ridge(at + by * wide, share.y);
}

fn together(at: vec2f, side: vec2f) -> Seen {
    let share = taken(at);
    let there = taken(at + side);
    var seen: Seen;
    seen.colour = both_colours(at, share.x);
    seen.body = both_bodies(at, share);
    seen.slope = vec2f(
        both_heights(at, vec2f(1.25, 0.0)) - both_heights(at, vec2f(-1.25, 0.0)),
        both_heights(at, vec2f(0.0, 1.25)) - both_heights(at, vec2f(0.0, -1.25)),
    );
    seen.beside = mix(height(live_height, at + side), height(next_height, at + side), there.x)
        + ridge(at + side, there.y);
    return seen;
}

fn lit(f: vec2f, at: vec2f, seen: Seen) -> vec4f {
    let unit = u.lamp.w;
    let answer = u.size.w;
    let to = towards(f);
    let far = dot(to, to);
    let l = to / sqrt(far);
    let shade = 1.0 - 0.55 * smoothstep(0.06, 0.5, seen.beside - seen.body.x);
    let n = normalize(vec3f(-seen.slope * u.size.z, 1.0));
    let play = heard(seen.body.y);
    let wet = exp(-max(0.0, seen.body.z) / 14.0);
    // 1 on flat paint.
    let diffuse = max(0.0, dot(n, l)) / l.z;
    let fall = 1.62 / (1.0 + far * 0.30);
    let s = max(0.0, dot(n, normalize(l + vec3f(0.0, 0.0, 1.0))));
    let glint = pow(s, 38.0) * (0.045 + 0.55 * answer * play + 0.30 * wet);
    let paint = seen.colour * seen.colour * (u.room.x + answer * (play - 0.3));
    var c = paint * (0.30 + 0.70 * min(diffuse, 2.2) * shade * fall);
    c += glint * fall * shade * mix(vec3f(1.0), TINT, 0.35) * 0.55;

    // The sleeve hangs a little off the wall. Its shadow gets shorter as the lamp comes over it.
    // It ends well before a fifth of the wall's unit.
    var dim = 1.0;
    let close = length(max(abs(f - u.sleeve.xy) - u.sleeve.zw, vec2f(0.0)));
    if close < unit * 0.2 {
        let v = u.sleeve.xy - u.lamp.xy;
        let d = v / max(length(v), 0.3 * unit) * unit * 0.035;
        let sq = abs(f - u.sleeve.xy - d) - u.sleeve.zw + unit * 0.02;
        let sd = length(max(sq, vec2f(0.0))) + min(max(sq.x, sq.y), 0.0);
        let there = min(u.room.z, 1.0);
        dim *= 1.0 - 0.62 * there * (1.0 - smoothstep(-unit * 0.03, unit * 0.11, sd));
        dim *= 1.0 - 0.45 * there * exp(-close / (unit * 0.012));
    }

    // A quieter place under the words.
    var quiet = 0.0;
    if u.words.z > 0.0 {
        let q = abs(f - u.words.xy) / u.words.zw;
        quiet = exp(-dot(q * q, q * q) * 0.9);
    }
    dim *= 1.0 - 0.52 * quiet * u.room.w;
    let edge = at - 0.5;
    dim *= 1.0 - 0.80 * dot(edge, edge);
    dim *= mix(u.room.y, 1.0, smoothstep(0.0, 0.22, 1.0 - at.y));
    c *= dim;

    // Never black, and never too bright for white words.
    let ground = u.ends.rgb * u.ends.rgb;
    c += ground * (1.0 - smoothstep(0.0, max(2.0 * bright(ground), 1e-6), bright(c)));
    // All of the paint gets darker by what flat paint would need, so that the strokes stay, and
    // only its peaks are cut.
    let even = bright(paint * (0.30 + 0.70 * fall)) * dim;
    let held = min(min(1.0, 0.8 * u.ends.w / max(even, 1e-6)), u.ends.w / max(bright(c), 1e-6));
    // From the letters it fades over more than their height, so that it has no edge. Most of
    // the wall needs no holding.
    if held < 1.0 {
        let letters = u.bands[1].zw;
        let off = length(max(abs(f - u.words.xy) - letters, vec2f(0.0))) / max(2.0 * letters.y, 1.0);
        c *= pow(held, exp(-off * off) * u.room.w);
    }
    c += (hash(f) - 0.5) * 0.0025;
    return vec4f(sqrt(max(c, vec3f(0.0))), 1.0);
}

@fragment fn one(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let f = position.xy;
    if hidden(f) {
        return vec4f(0.0, 0.0, 0.0, 1.0);
    }
    let at = f / u.size.xy;
    return lit(f, at, alone(live_colour, live_height, live_mark, u.px.xy, u.change.z, at, shift(f)));
}

@fragment fn two(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let f = position.xy;
    if hidden(f) {
        return vec4f(0.0, 0.0, 0.0, 1.0);
    }
    let at = f / u.size.xy;
    let side = shift(f);
    if u.change.y > 0.5 {
        // Clear of the blade only one of the walls is to be seen.
        let far = max(1.25 * max(u.px.xy, u.px.zw), 0.013 * u.lamp.w / u.size.xy);
        let reach = far.x + 0.25 * far.y;
        let x = blade(at);
        if x < -0.02 - reach {
            return lit(f, at, alone(live_colour, live_height, live_mark, u.px.xy, u.change.z, at, side));
        }
        if x > 0.05 + reach {
            return lit(f, at, alone(next_colour, next_height, next_mark, u.px.zw, u.change.w, at, side));
        }
    }
    return lit(f, at, together(at, side));
}

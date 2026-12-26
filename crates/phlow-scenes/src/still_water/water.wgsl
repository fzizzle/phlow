// Still Water, in five passes: the light a cover gives off, the sky, the slopes of the water, the
// drops on it, and the lake, which looks every point of the water up in the sky and in the cover.
// Lengths are in heights of the window. Heights in the picture count from below, as in the
// approved version; our own pictures are kept from the top down. Colours are linear until the
// last pass has made its tone.
struct Now {
    // The size of the picture, and what the sky spans.
    frame: vec4f,
    // The sides of the sleeve with the cover in front, and with the one behind.
    boxes: vec4f,
    // And how far the clouds have drifted.
    zenith: vec4f,
    // And how far the wind has blown.
    horizon: vec4f,
    // And how bright the light is.
    sun: vec4f,
    // And the height of the horizon.
    deep: vec4f,
    // Where the light stands, the storm, and how much the cover glows.
    light: vec4f,
    // The night, width over height, how far the shore has changed, the weight of the cover behind.
    mixes: vec4f,
    // Mist, chop, swell, and how rough the reflection is.
    water: vec4f,
    // The part of the next step that has passed, the fog of a passage, and what is added to the
    // levels of the two covers.
    fine: vec4f,
    // Encoded. And how far the bar is up.
    shade: vec4f,
    // In pixels: left, top, width, height.
    words: vec4f,
    // How far the words are up; in pixels where the shade begins, where the bar does, and a
    // logical one.
    bar: vec4f,
    // The finest levels of the two covers, and how far inside the sleeve nothing is drawn.
    bounds: vec4f,
}
@group(0) @binding(0) var<uniform> now: Now;

// How far away the sleeve is, how deep it stands in the water, and the height of the eye.
const FAR = 10.0;
const DIP = 0.036;
const EYE = 0.36;
const SKY = vec2f(960.0, 432.0);
const GLOW = vec2f(160.0, 72.0);

// ---- The light a cover gives off

@group(1) @binding(0) var glowing: texture_2d<f32>;

@fragment fn glow(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let g = vec2f(pos.x, GLOW.y - pos.y) / GLOW;
    let p = vec2f((g.x - 0.5) * now.frame.z, g.y * now.frame.w);
    let sides = now.boxes.xy;
    let level = max(6.0 + now.fine.z, 0.0);
    var sum = vec3f(0.0);
    for (var j = 0; j < 8; j++) {
        for (var i = 0; i < 8; i++) {
            let u = (vec2f(f32(i), f32(j)) + 0.5) / 8.0;
            let q = p - vec2f((u.x - 0.5) * sides.x, u.y * sides.y - DIP);
            let d = dot(q, q) / (sides.x * sides.x);
            let c = textureSampleLevel(glowing, clamped, vec2f(u.x, 1.0 - u.y), level).rgb;
            sum += pow(c, vec3f(2.2)) * 0.0062 * exp(-sqrt(d) * 3.1);
        }
    }
    return vec4f(sum, 1.0);
}

// ---- The sky: clouds, light, haze, far shore

@group(1) @binding(0) var clouds: texture_2d<f32>;
@group(1) @binding(1) var glow_front: texture_2d<f32>;
@group(1) @binding(2) var glow_behind: texture_2d<f32>;
@group(1) @binding(3) var shores: texture_2d<f32>;

fn cloud(p: vec2f) -> f32 { return textureSampleLevel(clouds, repeated, p, 0.0).r; }

@fragment fn sky(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let g = vec2f(pos.x, SKY.y - pos.y) / SKY;
    let p = vec2f((g.x - 0.5) * now.frame.z, g.y * now.frame.w);
    let e = p.y;
    let sides = now.boxes.xy;
    let zenith = now.zenith.rgb;
    let horizon = now.horizon.rgb;
    let sun = now.sun.rgb;
    let deep = now.deep.rgb;
    let drift = now.zenith.w;
    let on = now.sun.w;
    let storm = now.light.z;
    let air = now.light.w;
    let aspect = now.mixes.y;

    let s = vec2f(now.light.x * aspect, now.light.y);
    let q = p - s;
    let d = length(q);
    let near = exp(0.21 - sqrt(q.x * q.x + 0.02) * 1.5);
    let low = 1.0 - smoothstep(0.08, 0.26, s.y);
    var c = mix(horizon * (0.46 + 0.95 * near * on), zenith * (0.72 + 0.35 * near),
        1.0 - exp(-e * mix(5.2, 2.9, near)));

    // Clouds on a ceiling, so they close up towards the horizon.
    let per = 1.0 / (e + 0.07);
    let w = vec2f(p.x * per * 0.085 + 0.31, per * 0.23) + vec2f(drift * 0.0024, drift * 0.0010);
    let big = cloud(w * 0.61 + 0.2);
    let n = cloud(w) * 0.44 + cloud(w * 2.3 + 0.37) * 0.27 + cloud(w * 5.1 + 0.11) * 0.17
        + cloud(w * 11.7 + 0.7) * 0.12;
    let cl = smoothstep(mix(0.50, 0.38, storm), mix(0.70, 0.60, storm), n * 0.72 + big * 0.28);
    let halo = exp(-d * 4.6);
    let lit = 0.85 * halo + 0.26 * exp(-length(q * vec2f(0.5, 2.4)) * 4.0);
    let cc = mix(zenith * 0.55, horizon * (0.45 + 0.6 * near * on), 0.15 + 0.6 * exp(-e * 4.0))
        + sun * lit * (0.65 + 0.4 * low) * on * (1.25 - cl * 0.7);
    c = mix(c, cc, cl * 0.86 * smoothstep(0.0, 0.07, e));

    // The light is small, because it is far away; the haze makes it large.
    let veil = 1.0 - 0.55 * cl;
    c += sun * on * (0.12 * halo * (1.0 + 1.1 * low) + 0.55 * exp(-d * 17.0)
        + 0.9 * exp(-d * 60.0)) * veil;
    c += (sun * 0.7 + 0.5) * on * 5.0 * (1.0 - smoothstep(0.0085, 0.0135, d)) * veil;

    // While the light is behind the sleeve it burns round the edges.
    let rq = max(abs(p - vec2f(0.0, sides.y * 0.5 - DIP)) - sides * 0.5, vec2f(0.0));
    let rd = length(rq);
    let hid = (1.0 - smoothstep(sides.x * 0.5 - 0.09, sides.x * 0.5 + 0.03, abs(s.x))) * on;
    c += sun * hid * (0.40 * exp(-rd * 15.0) + 0.42 * exp(-rd * 3.9))
        * (0.08 + 1.75 * exp(-d * 3.1)) * (1.1 - 0.62 * cl) * (0.86 + 0.2 * air);
    let at = vec2f(g.x, 1.0 - g.y);
    var glow = textureSampleLevel(glow_front, clamped, at, 0.0).rgb;
    if now.mixes.w > 0.0 {
        glow = mix(glow, textureSampleLevel(glow_behind, clamped, at, 0.0).rgb, now.mixes.w);
    }
    c += glow * air;

    // The far shore: the shape of this song, end to end.
    let haze = mix(0.95, 0.6, storm);
    let far = horizon * (0.54 + 0.95 * near * on) + sun * 0.16 * near * near * on;
    c = mix(c, far, exp(-e * 17.0) * haze * 0.75);
    // Above their highest feathered edge the shores have no weight. Both source textures
    // are in [0, 1], and the larger edge is 0.006 + 0.019 + 0.004 + 0.0022.
    if e < 0.032 {
        let back = 0.006 + 0.019 * cloud(vec2f(p.x * 0.16 + 0.31, 0.3))
            + 0.004 * cloud(vec2f(p.x * 0.7 + 0.31, 0.6));
        c = mix(c, mix(deep, far, 0.74), (1.0 - smoothstep(back - 0.0022, back + 0.0022, e)) * 0.7);
        let two = textureSampleLevel(shores, clamped, vec2f(p.x / aspect + 0.5, 0.5), 0.0).rg;
        let h = mix(two.r, two.g, now.mixes.z);
        let front = 0.002 + 0.024 * h + 0.003 * cloud(vec2f(p.x * 1.1, 0.1));
        c = mix(c, mix(deep * 0.7, far, 0.30 + 0.25 * haze * exp(-e * 30.0)),
            (1.0 - smoothstep(front - 0.002, front + 0.002, e)) * 0.92);
    }
    c = mix(c, far, exp(-e * 150.0) * 0.5);

    // Quiet music lets the mist down on the lake.
    if now.water.x > 0.0 {
        let bank = cloud(vec2f(p.x * 0.16 + drift * 0.0016, e * 0.9 + 0.4)) * 0.65
            + cloud(vec2f(p.x * 0.43 - drift * 0.0011, e * 2.1 + 0.1)) * 0.35;
        c = mix(c, far * 1.12 + sun * 0.05 * near * on,
            now.water.x * (0.25 + 0.95 * smoothstep(0.3, 0.75, bank)) * exp(-e * 8.5) * 0.85);
    }
    return vec4f(c, 1.0);
}

// ---- The slopes of the water: rings from the sleeve, wind, drops

@group(1) @binding(0) var signal: texture_2d<f32>;
@group(1) @binding(1) var wind: texture_2d<f32>;

// The size of the slopes: half of each side of the picture.
fn slopes_size() -> vec2f { return ceil(now.frame.xy / 2.0); }

// The wind at a place on the water. `a` is as many times 1 / y, so from one row of the picture to
// the next it changes by a times `row`. Far away that is much: two samples lie along it, each of
// a level that holds half of it.
fn blown(a: vec2f, offset: vec2f, row: f32) -> vec3f {
    let v = a * row;
    let level = log2(max(128.0 * length(v), 1.0));
    let at = a + offset;
    return (textureSampleLevel(wind, repeated, at - v * 0.25, level).rgb
        + textureSampleLevel(wind, repeated, at + v * 0.25, level).rgb) * 0.5;
}

@fragment fn waves(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let size = slopes_size();
    let f = vec2f(pos.x, size.y - pos.y) / size.y;
    let y = now.deep.w - f.y;
    if y <= 0.0004 { return vec4f(0.0); }
    let z = EYE / y;
    let x = (f.x - 0.5 * size.x / size.y) * z;
    let row = 1.0 / (y * size.y);
    let blow = now.horizon.w;
    let a = vec2f(x * 0.115, z * 0.19);
    let t = vec2f(blow * 0.012, blow * 0.041);
    let n1 = blown(a * 0.55, t * 0.6, row);
    let n2 = blown(a * 2.7, t.yx * vec2f(-1.1, 1.0) + 0.4, row);
    let n3 = blown(a * vec2f(8.6, 9.4), t * 3.1 + 0.2, row);

    let k = vec2f(max(abs(x) - now.boxes.x * FAR * 0.5, 0.0) * sign(x), z - FAR);
    let r = length(k) + 1e-3;
    let tau = max(r + (n1.r - 0.5) * 2.6, 0.0) / TRAVEL;
    // The newest value belongs to the last step, `fine.x` of a step ago.
    let age = (tau * SIGNAL_RATE + 1.0 - now.fine.x + 0.5) / SIGNAL;
    let ring = textureSampleLevel(signal, clamped, vec2f(age, 0.5), 0.0).r;
    var s = k / r * ring * (1.25 / (1.0 + r * 0.13)) * (0.55 + 0.9 * n2.b) * now.water.z;
    s += ((n1.rg - 0.5) * 0.050 + (n2.rg - 0.5) * 0.085 + (n3.rg - 0.5) * 0.05) * now.water.y;
    return vec4f(s, 0.0, 1.0);
}

struct Fallen {
    @builtin(position) pos: vec4f,
    // On the water, from the middle of the drop.
    @location(0) q: vec2f,
    // Age and strength.
    @location(1) @interpolate(flat, either) life: vec2f,
}

// `d` is where the drop fell, to the side and away, its age and its strength.
@vertex fn fall(@builtin(vertex_index) i: u32, @location(0) d: vec4f) -> Fallen {
    let size = slopes_size();
    let c = vec2f(f32(i & 1u), f32(i >> 1u)) * 2.0 - 1.0;
    var q = c * (RING_SPEED * d.z + 0.35);
    let z = max(d.y + q.y, 0.32);
    let y = now.deep.w - EYE / z;
    let x = (d.x + q.x) / z * size.y / size.x * 2.0;
    q.y = z - d.y;
    var out: Fallen;
    // In perspective, so that a ring stays round on the water.
    out.pos = vec4f(x * z, (y * 2.0 - 1.0) * z, 0.0, z);
    if d.w <= 0.0 || d.z >= RING_LIFE { out.pos = vec4f(2.0, 2.0, 2.0, 1.0); }
    out.q = q;
    out.life = d.zw;
    return out;
}

@fragment fn ripple(in: Fallen) -> @location(0) vec4f {
    let r = length(in.q) + 1e-4;
    let a = in.life.x;
    // The ring is as wide and as faint at each distance as before it was slowed.
    let far = RING_SPEED * a;
    let u = (r - far) / (0.055 + 0.113 * far);
    let s = sin(u * 3.1) * exp(-u * u * 0.9) * exp(-far * 2.42)
        * (1.0 - smoothstep(0.75 * RING_LIFE, RING_LIFE, a));
    return vec4f(in.q / r * s * in.life.y, 0.0, 0.0);
}

// ---- The lake

@group(1) @binding(0) var skies: texture_2d<f32>;
@group(1) @binding(1) var slopes: texture_2d<f32>;
@group(1) @binding(2) var cover_front: texture_2d<f32>;
@group(1) @binding(3) var cover_behind: texture_2d<f32>;
@group(1) @binding(4) var grain: texture_2d<f32>;

fn sky_at(p: vec2f) -> vec3f {
    let at = vec2f(p.x / now.frame.z + 0.5, 1.0 - p.y / now.frame.w);
    return textureSampleLevel(skies, clamped, at, 0.0).rgb;
}

// The cover where a ray meets it at `h`, softer the further the water is before it.
fn card(cover: texture_2d<f32>, sides: vec2f, h: vec2f, k: f32, jitter: f32, fine: f32, bound: f32) -> vec4f {
    let u = vec2f(h.x / (sides.x * FAR) + 0.5, h.y / (sides.y * FAR));
    let w = 0.0025 + k * 0.02;
    let there = smoothstep(-w, w, u.x) * (1.0 - smoothstep(1.0 - w, 1.0 + w, u.x))
        * (1.0 - smoothstep(1.0 - w * 2.0, 1.0 + w * 2.0, u.y));
    if there <= 0.0 { return vec4f(0.0); }
    let level = max(k * 2.4 + fine, bound);
    let apart = 0.0015 + k * 0.021;
    var c = vec3f(0.0);
    for (var i = 0; i < 4; i++) {
        let at = clamp(vec2f(u.x, u.y + (f32(i) - 1.5 + jitter * 0.55) * apart), vec2f(0.004), vec2f(0.996));
        c += textureSampleLevel(cover, clamped, vec2f(at.x, 1.0 - at.y), level).rgb;
    }
    c *= 0.25;
    return vec4f(c * c * 1.04, 1.0) * there;
}

fn stars(p: vec2f, behind: vec3f) -> vec3f {
    let g = p * 58.0;
    let cell = floor(g);
    // The grain comes round after 128 cells, in a very wide window: other rows of it then.
    let i = vec2i(cell);
    let row = i.y + ((i.x + 64) >> 7u) * 53;
    let h = textureLoad(grain, vec2i(i.x, row) & vec2i(127), 0).rgb;
    let d = length(g - cell - 0.2 - 0.6 * h.xy);
    return vec3f(0.8, 0.9, 1.0) * (1.0 - smoothstep(0.0, 0.055, d)) * pow(h.z, 7.0) * 1.6
        * now.mixes.x * smoothstep(0.10, 0.5, p.y) / (1.0 + 9.0 * dot(behind, vec3f(1.0)));
}

// What a point `y` under the horizon shows, and how far that is the light itself, a glint. `at` is
// its place in the picture, 0 to 1.
fn mirror(px: f32, y: f32, at: vec2f, jitter: f32) -> vec4f {
    let yy = max(-y, 0.0006);
    let z = EYE / yy;
    let x = px * z;
    // Far away one pixel holds many waves: they smear the picture instead of bending it.
    let n = textureSampleLevel(slopes, clamped, at, 0.0).rg / (1.0 + z * z * 0.0045);
    let over = -(px * n.x + y + n.y) - yy * 0.2;
    let s = -yy * 0.2 - 0.5 * (over + sqrt(over * over + yy * yy * 0.12));
    var r = vec2f(px - 2.0 * s * n.x, y - 2.0 * s) / max(1.0 - 2.0 * s * n.y, 0.2);
    r.y = max(r.y, 0.0015);
    var c = sky_at(r);
    let sun = length(r - vec2f(now.light.x * now.mixes.y, now.light.y));
    var glint = now.sun.w * (1.0 - smoothstep(0.0115, 0.0165, sun));
    if z < FAR * 1.045 {
        let t = max(FAR - z, 0.0);
        let h = vec2f(x + r.x * t, r.y * t);
        let k = t / FAR * (0.25 + now.water.w);
        var a = card(cover_front, now.boxes.xy, h, k, jitter, now.fine.z, now.bounds.x);
        if now.mixes.w > 0.0 {
            let b = card(cover_behind, now.boxes.zw, h, k, jitter, now.fine.w, now.bounds.y);
            a = mix(a, b, now.mixes.w);
        }
        c = c * (1.0 - a.a) + a.rgb;
        glint *= 1.0 - a.a;
    }
    let look = clamp(yy * 1.45 + 0.02 + n.y * 2.9 * smoothstep(0.0, 0.10, yy), 0.0, 1.0);
    c = mix(now.deep.rgb * 0.42, c, 0.12 + 0.88 * pow(1.0 - look, 2.6));
    let mist = now.water.x * 0.62 * (1.0 - exp(-max(z - 2.2, 0.0) * 0.075));
    return vec4f(mix(c, sky_at(vec2f(px, 0.002)), max(0.75 * exp(-yy * 140.0), mist)), glint);
}

// What a colour of this light is taken down by where `most` can be read on. Light comes near it and
// never over it, and lighter water stays the lighter: a hard limit would make one flat tone of it,
// with an edge. Dark water hardly changes, and a hue stays.
fn held(light: f32, most: f32) -> f32 {
    let r = light / most;
    return pow(1.0 + r * r, -0.5 / 2.2);
}

// Darkens what is under the bar, and holds the light back under the bar and the words, so that
// they can be read on any water. Encoded colours; `at` counts from the top.
fn readable(colour: vec3f, at: vec2f, glint: f32) -> vec3f {
    let up = now.shade.w;
    if up + now.bar.x <= 0.0 { return colour; }
    let unit = now.bar.w;
    let ramp = clamp((at.y - now.bar.y) / (now.bar.z + 23.0 * unit - now.bar.y), 0.0, 1.0);
    let c = mix(colour, now.shade.rgb, 0.648 * up * ramp);

    let off = max(max(now.words.xy - at, at - now.words.xy - now.words.zw), vec2f(0.0));
    // Away from the words the limit rises. Fast upwards, where the water grows lighter by itself, and
    // slowly to the side, where an edge would show. White that is held back turns grey, so a glint
    // is only close to the letters.
    let d = length(off * mix(vec2f(0.25, 1.1), vec2f(6.0), glint)) / (0.09 * now.frame.y);
    let most = 0.11 * exp(min(d * d, 20.0));
    let bar = up * smoothstep(now.bar.z - 60.0 * unit, now.bar.z, at.y);
    let light = dot(pow(c, vec3f(2.2)), vec3f(0.2126, 0.7152, 0.0722));
    return c * min(mix(1.0, held(light, most), now.bar.x), mix(1.0, held(light, 0.085), bar));
}

@fragment fn lake(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let size = now.frame.xy;
    let f = vec2f(pos.x, size.y - pos.y);
    let y = f.y / size.y - now.deep.w;
    let px = (f.x - 0.5 * size.x) / size.y;
    // The sleeve hides it.
    let inside = now.boxes.xy * 0.5 - now.bounds.z;
    if all(abs(vec2f(px, y - now.boxes.y * 0.5 + DIP)) < inside) { return vec4f(now.shade.rgb, 1.0); }

    let jitter = textureLoad(grain, vec2i(f) & vec2i(127), 0).r - 0.5;
    var c: vec3f;
    var glint = 0.0;
    if y > 0.0 {
        c = sky_at(vec2f(px, y));
        if now.mixes.x > 0.02 { c += stars(vec2f(px, y), c); }
    } else {
        let seen = mirror(px, y, pos.xy / size, jitter);
        c = seen.rgb;
        glint = seen.a;
    }
    let fog = now.horizon.rgb * (0.8 + 0.5 * (1.0 - smoothstep(0.0, 0.5, abs(y))));
    c = mix(c, fog, now.fine.y);
    c = c * (1.0 + c * 0.12) / (1.0 + c * 0.55);
    let bright = 1.055 * pow(max(c, vec3f(0.0031)), vec3f(1.0 / 2.4)) - 0.055;
    c = min(select(c * 12.92, bright, c >= vec3f(0.0031308)), vec3f(1.0));
    c = mix(c, c * c * (3.0 - 2.0 * c), 0.42);
    c = readable(c, pos.xy, glint);
    return vec4f(c + jitter / 190.0, 1.0);
}

// The room, four sheets printed from the cover, the shadow of the sleeve and the grain. Colours
// are encoded as the screen wants them, and are mixed so.
struct Sheet {
    // Its middle, and the cosine and sine of its angle over its radius.
    turn: vec4f,
    // The cosine and sine of the reflection, how strongly it sounds, and the size of a pixel.
    ray: vec4f,
    // And how strongly the cover is printed.
    ink: vec4f,
    // Two corners, how soft the edge is to each side, and the level of the cover.
    edge: vec4f,
}
struct Now {
    // From pixels to the place around the sleeve: times x, plus yz. Times w: heights of the window.
    frame: vec4f,
    // Left, top, right and bottom, in heights of the window.
    sleeve: vec4f,
    // And where the words begin.
    ground: vec4f,
    // And a logical pixel.
    wall: vec4f,
    // And how far across the lamp is.
    lamp: vec4f,
    // And how much light the stock gives back.
    cool: vec4f,
    // The wide light across and down, and the tones that print as black and as bare paper.
    across: vec4f,
    down: vec4f,
    // The light in the corner. Its place is in the last number here and of the next.
    corner: vec4f,
    gold: vec4f,
    paper: vec4f,
    // The middle of the detail in the cover, and its size.
    detail: vec4f,
    // The part of the cover that is printed.
    hold: vec4f,
    sheets: array<Sheet, 4>,
}
@group(0) @binding(0) var<uniform> now: Now;
@group(1) @binding(0) var cover: texture_2d<f32>;
@group(1) @binding(1) var silk: texture_2d<f32>;
@group(1) @binding(2) var grain: texture_2d<f32>;

fn tail(x: f32) -> f32 { return 1.0 / (1.0 + x * x); }
// The same of a length times k.
fn glow(v: vec2f, k: f32) -> f32 { return 1.0 / (1.0 + k * k * dot(v, v)); }

// Ink and the unprinted areas of the acetate transmit different light. `page` is the side of the
// sheet, `disc` the pressing.
fn sheet(back: vec3f, p: vec2f, s: Sheet, page: f32, disc: bool) -> vec3f {
    let v = p - s.turn.xy;
    let q = vec2f(s.turn.z * v.x - s.turn.w * v.y, s.turn.w * v.x + s.turn.z * v.y);
    let r = length(q);
    var d = r - 1.0;
    if !disc {
        let corner = select(s.edge.y, s.edge.x, q.x * q.y > 0.0);
        let edge = abs(q) - 1.0 + corner;
        d = min(max(edge.x, edge.y), 0.0) + length(max(edge, vec2f())) - corner;
        if page == 0.0 { d = max(d, 0.38 - length(q - vec2f(0.05, 0.13))); }
    }
    let under = back * (1.0 - 0.33 * tail(max(0.0, d - 0.031 * q.y) * 8.0));
    let soft = s.edge.z;
    if d >= soft { return under; }

    let place = q * (0.42 - 0.19 * abs(page)) + page * vec2f(0.26, 0.083);
    let at = clamp(now.detail.xy + now.detail.zw * place, now.hold.xy, now.hold.zw);
    let printed = textureSampleLevel(cover, clamped, at, s.edge.w).rgb;
    let relief = smoothstep(now.across.w, now.down.w, dot(printed, vec3f(0.29, 0.57, 0.14)));
    let gold = now.gold.rgb;
    let pulse = s.ray.z;
    // The finest line that a pixel can show.
    let finest = 1.0 / s.ray.w;
    // A reflection passes over the paper as it tips.
    let band = tail((s.ray.x * q.x - s.ray.y * q.y + 0.41) * 3.2);
    let lit = 0.51 - 0.26 * q.y + 0.11 * abs(q.x);
    let light = 0.25 + 0.36 * lit + 0.106 * pulse + 0.13 * tail((d + 0.12) * 7.0) + 0.20 * band;
    let ink = mix(s.ink.rgb, gold, 0.245 * band);
    let strength = s.ink.w;
    var col = ink * (light + strength * (relief - 0.5)) + 0.13 * strength * printed;
    col += 0.075 * gold * tail(d * min(98.0, finest));
    if disc {
        let sheen = tail((abs(dot(q, vec2f(0.73, 0.68))) / max(0.001, r) - 0.095) * 7.0);
        col += sheen * (0.16 + 0.09 * pulse) * gold;
        col += 0.1 * ink * tail((r - 0.947) * min(140.0, finest));
        let label = mix(ink * 0.31 + gold * 0.44, now.paper.rgb, relief);
        let rim = max(0.0035, 0.58 * s.ray.w);
        col = mix(col, label, 1.0 - smoothstep(0.3435 - rim, 0.3435 + rim, r));
        col += 0.062 * gold * tail((r - 0.365) * min(124.0, finest));
        let hole = max(0.003, 0.58 * s.ray.w);
        col = mix(col, now.ground.rgb, 1.0 - smoothstep(0.017 - hole, 0.017 + hole, r));
    }
    col *= now.cool.w;
    return mix(under, 0.49 * under + 0.79 * col, 1.0 - smoothstep(-soft, soft, d));
}

// Near enough for a shadow.
fn erf(x: vec2f) -> vec2f {
    let s = x * x;
    return sign(x) * sqrt(1.0 - exp(-s * (1.2732 + 0.147 * s) / (1.0 + 0.147 * s)));
}

// One soft box of the sleeve's shadow, laid on. Lengths are in heights of the window.
fn shade(back: vec3f, at: vec2f, y: f32, blur: f32, spread: f32, colour: vec3f, strength: f32) -> vec3f {
    let near = now.sleeve.xy + vec2f(-spread, y - spread);
    let far = now.sleeve.zw + vec2f(spread, y + spread);
    if any(far <= near) { return back; }
    let k = 1.4142135 / blur;
    let part = 0.5 * (erf((at - near) * k) - erf((at - far) * k));
    return mix(back, colour, strength * part.x * part.y);
}

@fragment fn print(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    let at = pixel.xy * now.frame.w;
    // The sleeve hides it.
    if all(at > now.sleeve.xy + 0.01) && all(at < now.sleeve.zw - 0.01) {
        return vec4f(now.ground.rgb, 1.0);
    }
    let p = pixel.xy * now.frame.x + now.frame.yz;
    var col = now.wall.rgb;
    col += now.lamp.rgb * glow(p - vec2f(now.lamp.w, -0.17), 2.5);
    col += now.cool.rgb * glow(p - vec2f(-0.29, 0.12), 3.0);
    col += 0.038 * textureSampleLevel(silk, repeated, p * 0.39, 0.0).r;
    // Complementary light on the wall shifts between the two inks.
    col += (p.x * now.across.rgb + p.y * now.down.rgb) * glow(p, 2.5);
    col += now.corner.rgb * glow(p - vec2f(now.corner.w, now.gold.w), 3.75);

    col = sheet(col, p, now.sheets[0], -1.0, false);
    col = sheet(col, p, now.sheets[1], 1.0, false);
    col = sheet(col, p, now.sheets[2], 0.0, false);
    col = sheet(col, p, now.sheets[3], 0.0, true);

    col *= 1.0 - 0.33 * smoothstep(0.32, 0.93, at.y);
    // Behind the words the light may swell only as far as they can bear. Under the first number
    // nothing changes; the second is never reached and with the grain leaves the title its 7:1.
    let bright = dot(col * col, vec3f(0.213, 0.715, 0.072));
    let over = max(0.0, bright - 0.055);
    let held = min(bright, 0.055) + 0.037 * (1.0 - exp(-over / 0.037));
    let words = now.ground.w;
    col *= mix(1.0, sqrt(held / max(bright, 0.001)), smoothstep(words - 0.42, words, at.y));
    // It hides the steps between two of the screen's colours, too.
    col += 0.075 * (textureLoad(grain, vec2u(pixel.xy) % 512u, 0).r - 0.5);

    col = saturate(col);
    let point = now.wall.w;
    let shadow = vec3f(6.0, 3.0, 5.0) / 255.0;
    col = shade(col, at, 0.03, 0.08, -0.016, shadow, 0.67);
    col = shade(col, at, 0.014, 0.03, -0.0045, vec3f(9.0, 5.0, 5.0) / 255.0, 0.42);
    col = shade(col, at, 2.0 * point, 6.0 * point, 0.0, shadow, 0.314);
    return vec4f(col, 1.0);
}

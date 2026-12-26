// One wall into another sheet, as it is or taken down with a wide knife; or two that are
// changing over into one.
struct Carry {
    change: vec4f,
    // The bare wall, and whether to scrape.
    base: vec4f,
    // Size of the target, and the unit of the wall in pixels.
    size: vec4f,
}
@group(0) @binding(0) var<uniform> u: Carry;

struct Sheet {
    @location(0) colour: vec4f,
    @location(1) height: vec4f,
    // Time, band.
    @location(2) mark: vec4f,
}

@fragment fn carry(@builtin(position) position: vec4f) -> Sheet {
    let at = position.xy / u.size.xy;
    let colour = textureSampleLevel(live_colour, clamped, at, 0.0);
    let height = textureSampleLevel(live_height, clamped, at, 0.0);
    let mark = textureSampleLevel(live_mark, clamped, at, 0.0);
    if u.base.w < 0.5 {
        return Sheet(colour, height, mark);
    }
    // A painter takes the old picture down before beginning again. Its ghost stays.
    let f = vec2f(at.x, 1.0 - at.y) * u.size.xy / u.size.z;
    let streak = noise(vec2f(f.x * 1.3, f.y * 34.0));
    let thin = noise(vec2f(f.x * 2.6 + 9.0, f.y * 110.0));
    let reach = (0.10 + 0.20 * noise(vec2f(f.x * 0.7, f.y * 9.0))) * u.size.z / u.size.x;
    var s = vec3f(0.0);
    var h = 0.0;
    var w = 0.0;
    for (var i = 0; i < 9; i++) {
        let t = f32(i) / 8.0;
        let k = 1.0 - 0.7 * t;
        let p = at - vec2f(t * reach, 0.0);
        s += textureSampleLevel(live_colour, clamped, p, 0.0).rgb * k;
        h += textureSampleLevel(live_height, clamped, p, 0.0).r * k;
        w += k;
    }
    s /= w;
    h /= w;
    var m = mix(colour.rgb, s, 0.62 + 0.3 * streak);
    m = mix(m, u.base.rgb, 0.10 + 0.30 * streak * thin + 0.08 * thin);
    return Sheet(
        vec4f(m * (0.93 + 0.10 * thin), 1.0),
        vec4f(height.r * 0.20 + h * 0.16 + 0.10 * thin + 0.10 * streak, 0.0, 0.0, 1.0),
        vec4f(-60.0, mark.g, 0.0, 1.0),
    );
}

@fragment fn bake(@builtin(position) position: vec4f) -> Sheet {
    let at = position.xy / u.size.xy;
    let share = taken(at);
    let b = both_bodies(at, share);
    // All of it on the clock of the next wall.
    return Sheet(
        vec4f(both_colours(at, share.x), 1.0),
        vec4f(b.x, 0.0, 0.0, 1.0),
        vec4f(u.change.w - b.z, b.y, 0.0, 1.0),
    );
}

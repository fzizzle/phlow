fn hash(at: vec2f) -> f32 {
    var p = fract(at * vec2f(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

fn noise(at: vec2f) -> f32 {
    // Whole numbers: next to each other two cells have to agree on a corner to the last digit,
    // which fast maths on floats may spoil.
    let i = vec2i(floor(at));
    var f = fract(at);
    f *= f * (3.0 - 2.0 * f);
    return mix(
        mix(hash(vec2f(i)), hash(vec2f(i + vec2i(1, 0))), f.x),
        mix(hash(vec2f(i + vec2i(0, 1))), hash(vec2f(i + vec2i(1, 1))), f.x),
        f.y,
    );
}

// A plain ground with a soft band where the song is.
struct Now {
    ground: vec4f,
    light: vec4f,
    // Where the band is, how wide, how strong, and the width of the picture in pixels.
    band: vec4f,
}
@group(0) @binding(0) var<uniform> now: Now;
@group(1) @binding(0) var grain: texture_2d<f32>;

@fragment fn plain(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let away = (at.x / now.band.w - now.band.x) / now.band.y;
    let colour = mix(now.ground.rgb, now.light.rgb, now.band.z * exp(-away * away));
    // The grain hides the steps between two of the screen's colours.
    let speck = textureSampleLevel(grain, nearest, at.xy / 128.0, 0.0).r - 0.5;
    return vec4f(colour + speck / 190.0, 1.0);
}

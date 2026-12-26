// Stands before every shader of a scene. Each declares its own block of uniforms, only `vec4f`,
// as @group(0) @binding(0), and its textures from @group(1) @binding(0).
@group(0) @binding(1) var clamped: sampler;
@group(0) @binding(2) var repeated: sampler;
@group(0) @binding(3) var nearest: sampler;

// One triangle over the whole target.
@vertex fn full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(p * 2.0 - 1.0, 0.0, 1.0);
}

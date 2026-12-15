// Bloom (post-processing): the dual filter (Marius Bjørge, "Bandwidth-Efficient
// Rendering", SIGGRAPH 2015). Each pass is a fullscreen triangle over one
// level of the chain; the tap weights define the filter, they aren't tunables.

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;

// Must match `Uniforms` in src/gpu/bloom.rs.
struct Uniforms {
    // x: upsample radius in source texels (`Bloom::radius`).
    params: vec4<f32>,
};

@group(0) @binding(2) var<uniform> u: Uniforms;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// One triangle that covers the target.
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VsOut {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: VsOut;
    out.position = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(uv.x, 1.0 - uv.y);
    return out;
}

fn tap(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(source, samp, uv, 0.0).rgb;
}

// Down: the centre plus four diagonal taps half a target texel away. Each
// bilinear tap averages a 2×2 block, so a 2× step reads a 4×4 footprint.
@fragment
fn fs_down(in: VsOut) -> @location(0) vec4<f32> {
    let h = fwidth(in.uv) * 0.5;
    var sum = tap(in.uv) * 4.0;
    sum += tap(in.uv + vec2<f32>(-h.x, -h.y));
    sum += tap(in.uv + vec2<f32>(h.x, -h.y));
    sum += tap(in.uv + vec2<f32>(-h.x, h.y));
    sum += tap(in.uv + vec2<f32>(h.x, h.y));
    return vec4<f32>(sum / 8.0, 1.0);
}

// Up: a tent of eight taps around the centre, in texels of the smaller source
// level, scaled by the radius. Added into the larger level by the blend state.
@fragment
fn fs_up(in: VsOut) -> @location(0) vec4<f32> {
    let h = u.params.x / vec2<f32>(textureDimensions(source));
    var sum = tap(in.uv + vec2<f32>(-2.0 * h.x, 0.0));
    sum += tap(in.uv + vec2<f32>(2.0 * h.x, 0.0));
    sum += tap(in.uv + vec2<f32>(0.0, -2.0 * h.y));
    sum += tap(in.uv + vec2<f32>(0.0, 2.0 * h.y));
    sum += tap(in.uv + vec2<f32>(-h.x, -h.y)) * 2.0;
    sum += tap(in.uv + vec2<f32>(h.x, -h.y)) * 2.0;
    sum += tap(in.uv + vec2<f32>(-h.x, h.y)) * 2.0;
    sum += tap(in.uv + vec2<f32>(h.x, h.y)) * 2.0;
    return vec4<f32>(sum / 12.0, 1.0);
}

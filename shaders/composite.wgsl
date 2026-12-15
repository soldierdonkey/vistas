// Composite (post-processing): the HDR scene plus bloom, exposed, tonemapped,
// vignetted and grained, onto the screen. The surface view is sRGB, so this
// writes linear colour.

@group(0) @binding(0) var hdr: texture_2d<f32>;
@group(0) @binding(1) var bloom: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

// Must match `Uniforms` in src/gpu/composite.rs.
struct Uniforms {
    // x: exposure; y: bloom intensity ÷ bloom levels; z: grain; w: vignette.
    look: vec4<f32>,
    // x: frame number, for the grain.
    frame: vec4<f32>,
};

@group(0) @binding(3) var<uniform> u: Uniforms;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// One triangle that covers the screen.
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VsOut {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: VsOut;
    out.position = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(uv.x, 1.0 - uv.y);
    return out;
}

// Krzysztof Narkowicz's fit of the ACES filmic curve. The numbers define the
// curve itself; they are not tunables.
fn tonemap_aces(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

// A uniform random number in [0, 1) per pixel and frame (PCG hash).
fn hash(p: vec3<u32>) -> f32 {
    var v = p.x * 1664525u + p.y * 1013904223u + p.z * 2654435769u;
    v = v * 747796405u + 2891336453u;
    v = ((v >> ((v >> 28u) + 4u)) ^ v) * 277803737u;
    v = (v >> 22u) ^ v;
    return f32(v) / 4294967296.0;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let scene = textureLoad(hdr, vec2<i32>(in.position.xy), 0).rgb;
    let glow = textureSampleLevel(bloom, samp, in.uv, 0.0).rgb;
    let hdr_colour = max(scene + glow * u.look.y, vec3<f32>(0.0)) * u.look.x;

    var colour = tonemap_aces(hdr_colour);

    // Darken toward the corners: r is 0 at the centre and 1 in the corners.
    let r2 = dot(in.uv * 2.0 - 1.0, in.uv * 2.0 - 1.0) * 0.5;
    colour *= 1.0 - u.look.w * r2;

    // Grain in display space (about sRGB), so it's even from dark to light.
    // It also dithers the bloom's soft gradients.
    let noise = hash(vec3<u32>(vec2<u32>(in.position.xy), u32(u.frame.x))) - 0.5;
    let display = pow(colour, vec3<f32>(1.0 / 2.2)) + noise * u.look.z;
    colour = pow(max(display, vec3<f32>(0.0)), vec3<f32>(2.2));

    return vec4<f32>(colour, 1.0);
}

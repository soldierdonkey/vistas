// The line pass (line-renderer): every segment is an instance, expanded in
// screen space into a quad around it, so a line keeps its width in pixels.
// The fragment shader turns the distance to the segment into a bright core
// with a 1-pixel anti-aliased edge and a soft halo, added into the HDR target.

const MAX_MATERIALS: u32 = 24u;
// Widths and glow come from `Palette`; the numbers in the code are the shape of
// the quad and of the anti-aliased edge.
// Material flags, as in src/gpu/lines.rs.
const ICE_DISPLACE: u32 = 1u;
const SHORE_FADE: u32 = 2u;
const NO_HALO: u32 = 4u;
// `Segment::flags`: pinned to the near plane, over everything.
const OVERLAY: u32 = 1u;
// `Segment::flags`: a polyline piece, cut square at its ends.
const JOINT: u32 = 2u;
// `Segment::flags`: given in logical pixels from the top-left, over everything.
const SCREEN: u32 = 4u;
// `Segment::flags` from this bit up: 1 + the tree it moves with, or 0.
const TREE_SHIFT: u32 = 8u;

struct Material {
    // rgb: colour × intensity; a: core width in logical pixels.
    colour_width: vec4<f32>,
    // x: material flags.
    flags: vec4<u32>,
};

// Must match `Uniforms` in src/gpu/lines.rs.
struct Uniforms {
    view_proj: mat4x4<f32>,
    // x, y: viewport in physical pixels; z: scale factor; w: occluder depth bias.
    viewport: vec4<f32>,
    // x: glow radius in logical pixels; y: glow strength; z: shoreline fade in metres;
    // w: how far lines on the ice are lifted off it, in metres.
    glow: vec4<f32>,
    // World XZ → the lake textures: xy the corner, zw the size in metres.
    lake_map: vec4<f32>,
    // The impact light: xyz the beam's landing point, w its strength (0: off).
    impact_point: vec4<f32>,
    // rgb its colour, w its falloff radius in metres.
    impact_colour: vec4<f32>,
    // x: brightness of the scene, everything but screen-space segments;
    // yzw: the trees' shake (see `moved_with_tree` in sway.wgsl).
    scene: vec4<f32>,
    materials: array<Material, MAX_MATERIALS>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
// Signed distance to the shoreline in metres, negative on the lake.
@group(0) @binding(1) var lake_sdf: texture_2d<f32>;
// The drawn height of the ice in metres, from ice.wgsl; 0 off the lake.
@group(0) @binding(2) var ice_height: texture_2d<f32>;

struct Instance {
    @location(0) a: vec3<f32>,
    @location(1) material: u32,
    @location(2) b: vec3<f32>,
    @location(3) flags: u32,
    @location(4) intensity: f32,
    @location(5) width: f32,
};

struct VsOut {
    @builtin(position) position: vec4<f32>,
    // Physical pixels: x along the segment from `a`, y across it from the centre line.
    @location(0) local: vec2<f32>,
    // Physical pixels: x the segment's length on screen, y the core's half-width.
    @location(1) @interpolate(flat) size: vec2<f32>,
    @location(2) @interpolate(flat) colour: vec3<f32>,
    // World position of the fragment, following the segment.
    @location(3) world: vec3<f32>,
    // x: material flags; y: segment flags.
    @location(4) @interpolate(flat) flags: vec2<u32>,
};

// Clip position → physical pixels, y up (the quad is built in this space).
fn to_px(clip: vec4<f32>) -> vec2<f32> {
    return (clip.xy / clip.w * 0.5 + 0.5) * u.viewport.xy;
}

// Logical pixels from the top-left → physical pixels, y up.
fn screen_px(p: vec2<f32>) -> vec2<f32> {
    let px = p * u.viewport.z;
    return vec2<f32>(px.x, u.viewport.y - px.y);
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32, inst: Instance) -> VsOut {
    let material = u.materials[min(inst.material, MAX_MATERIALS - 1u)];
    let scale = u.viewport.z;
    let width = material.colour_width.a * inst.width * scale;
    // Lines thinner than a pixel are drawn a pixel wide and dimmed instead (fs_main).
    let half_width = max(width, 1.0) * 0.5;
    // Far enough out that the halo has faded to nothing (e^-6.25 ≈ 0.002).
    var reach = half_width + 0.5;
    if ((material.flags.x & NO_HALO) == 0u) {
        reach += 2.5 * u.glow.x * scale;
    }

    var a = inst.a;
    var b = inst.b;
    let tree = inst.flags >> TREE_SHIFT;
    if (tree != 0u) {
        a = moved_with_tree(a, tree - 1u, u.scene.yzw);
        b = moved_with_tree(b, tree - 1u, u.scene.yzw);
    }
    if ((material.flags.x & ICE_DISPLACE) != 0u) {
        a.y += lake_sample(ice_height, u.lake_map, a.xz) + u.glow.w;
        b.y += lake_sample(ice_height, u.lake_map, b.xz) + u.glow.w;
    }
    let ca = u.view_proj * vec4<f32>(a, 1.0);
    let cb = u.view_proj * vec4<f32>(b, 1.0);
    let screen = (inst.flags & SCREEN) != 0u;
    var pa = to_px(ca);
    var pb = to_px(cb);
    if (screen) {
        pa = screen_px(inst.a.xy);
        pb = screen_px(inst.b.xy);
    }
    let delta = pb - pa;
    let len = length(delta);
    // A dot has no direction; any will do.
    let dir = select(vec2<f32>(1.0, 0.0), delta / len, len > 1e-4);
    let normal = vec2<f32>(-dir.y, dir.x);

    // Triangle strip: (a, −), (a, +), (b, −), (b, +).
    let end = f32(index >> 1u);
    let side = f32(index & 1u) * 2.0 - 1.0;
    let cap = select(reach, 0.0, (inst.flags & JOINT) != 0u);
    let along = select(-cap, len + cap, end > 0.5);
    let px = pa + dir * along + normal * side * reach;

    // Depth follows the segment itself, extended over the round ends, so the
    // whole quad sits at the depth of the nearest point of the line. (Lerping
    // from end to end of the quad would shift it by the cap length.)
    let za = ca.z / ca.w;
    let zb = cb.z / cb.w;
    var z = clamp(za + (zb - za) * select(0.0, along / len, len > 1e-4), 0.0, 1.0);
    if ((inst.flags & (OVERLAY | SCREEN)) != 0u) {
        z = 0.0;
    }

    var out: VsOut;
    out.position = vec4<f32>(px / u.viewport.xy * 2.0 - 1.0, z, 1.0);
    out.local = vec2<f32>(along, side * reach);
    out.size = vec2<f32>(len, half_width);
    // Sub-pixel lines keep their brightness per unit length by dimming.
    out.colour = material.colour_width.rgb * inst.intensity * min(width, 1.0);
    out.world = mix(a, b, select(0.0, along / len, len > 1e-4));
    out.flags = vec2<u32>(material.flags.x, inst.flags);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // Distance to the segment (a capsule, so the ends are round).
    let beyond = max(max(-in.local.x, in.local.x - in.size.x), 0.0);
    let d = length(vec2<f32>(beyond, in.local.y));
    let half_width = in.size.y;

    // The core, with a 1-pixel ramp at its edge: this is the anti-aliasing.
    let core = clamp(half_width + 0.5 - d, 0.0, 1.0);
    // A Gaussian halo from the core's edge outward.
    let radius = max(u.glow.x * u.viewport.z, 1e-3);
    let outside = max(d - half_width, 0.0) / radius;
    var glow = u.glow.y * exp(-outside * outside);
    if ((in.flags.x & NO_HALO) != 0u) {
        glow = 0.0;
    }

    var fade = 1.0;
    if ((in.flags.x & SHORE_FADE) != 0u) {
        fade = smoothstep(0.0, max(u.glow.z, 1e-3), -lake_sample(lake_sdf, u.lake_map, in.world.xz));
    }

    // The beam creates light where it lands: every line near the landing point
    // takes on some. The cursor ring and the text are not part of the scene.
    var light = vec3<f32>(0.0);
    if ((in.flags.y & (OVERLAY | SCREEN)) == 0u) {
        let off = distance(in.world, u.impact_point.xyz) / max(u.impact_colour.w, 1e-3);
        light = u.impact_colour.rgb * u.impact_point.w * exp(-off * off);
    }

    let brightness = select(u.scene.x, 1.0, (in.flags.y & SCREEN) != 0u);
    return vec4<f32>((in.colour + light) * max(core, glow) * fade * brightness, 0.0);
}

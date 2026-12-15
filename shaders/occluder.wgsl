// The occluder pre-pass (line-renderer): solid geometry in pure black, writing
// depth, so lines behind it fail the depth test. Pushed back by a small depth
// bias so lines lying on a surface stay in front of it.

// The start of `Uniforms` in src/gpu/lines.rs; the rest isn't needed here.
struct Uniforms {
    view_proj: mat4x4<f32>,
    // w: depth bias, in NDC depth.
    viewport: vec4<f32>,
    glow: vec4<f32>,
    // World XZ → the lake textures: xy the corner, zw the size in metres.
    lake_map: vec4<f32>,
    impact_point: vec4<f32>,
    impact_colour: vec4<f32>,
    // yzw: the trees' shake (see `moved_with_tree` in sway.wgsl).
    scene: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
// The drawn height of the ice in metres, from ice.wgsl; 0 off the lake.
@group(0) @binding(2) var ice_height: texture_2d<f32>;

fn project(position: vec3<f32>) -> vec4<f32> {
    var clip = u.view_proj * vec4<f32>(position, 1.0);
    clip.z = min(clip.z + u.viewport.w * clip.w, clip.w);
    return clip;
}

@vertex
fn vs_main(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    return project(position);
}

// The snow and ice surface, which moves with the ice.
@vertex
fn vs_surface(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    return project(position + vec3<f32>(0.0, lake_sample(ice_height, u.lake_map, position.xz), 0.0));
}

// The trees' cones, `TREE_VERTICES` each, in order.
@vertex
fn vs_tree(@builtin(vertex_index) index: u32, @location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    return project(moved_with_tree(position, index / TREE_VERTICES, u.scene.yzw));
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
}

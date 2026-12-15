// The readback (instrument), concatenated after common.wgsl: samples what the
// CPU needs from the GPU each frame.

// Must match `ProbeUniforms` in src/gpu/readback.rs.
struct ProbeUniforms {
    // The rectangle `ice_height` covers: xy the corner, zw the size (world X, Z).
    lake_map: vec4<f32>,
    // xy: each foot on the ice (world X, Z).
    feet: array<vec4<f32>, 3>,
    // xyz: where the wind is heard; w: time, s.
    ear: vec4<f32>,
};

@group(1) @binding(0) var<uniform> u: ProbeUniforms;
@group(1) @binding(1) var ice_height: texture_2d<f32>;
// xyz: the ice height under the three feet, m; w: the wind speed, m/s.
@group(1) @binding(2) var<storage, read_write> result: vec4<f32>;

@compute @workgroup_size(1)
fn probe() {
    result = vec4<f32>(
        lake_sample(ice_height, u.lake_map, u.feet[0].xy),
        lake_sample(ice_height, u.lake_map, u.feet[1].xy),
        lake_sample(ice_height, u.lake_map, u.feet[2].xy),
        length(wind(u.ear.xyz, u.ear.w)),
    );
}

// The ice (ice), concatenated after common.wgsl: a damped wave equation on a
// heightfield over the lake, pushed down by the wind's pressure.
//
// A state texel is (height, vertical speed). Each frame: `force` turns the wind
// into pressure on a coarser grid, `step` runs once per fixed timestep from one
// state texture to the other, `kick` starts the rings of this frame's cracks, and `publish`
// writes the drawn height that everything else reads.

// Must match `IceUniforms` in src/sim/ice.rs.
struct IceUniforms {
    // The rectangle the heightfield covers: xy the corner, zw the size (world X, Z).
    lake_map: vec4<f32>,
    // x: timestep, s; y: wave speed, m/s; z: damping, 1/s; w: viscosity, m²/s.
    wave: vec4<f32>,
    // x: stiffness, 1/s²; y: pressure coefficient, 1/m; z: the running mean's
    // blend for this frame, 0–1; w: time, s.
    force: vec4<f32>,
    // x: drawn per simulated height; y: the largest drawn height, m; z: kicks in use;
    // w: the width of a kick's ring, as a share of its radius.
    draw: vec4<f32>,
    // This frame's kicks (MAX_KICKS in src/sim/ice.rs): xy where (world X, Z);
    // z: ring radius, m; w: speed it adds, m/s.
    kicks: array<vec4<f32>, 4>,
};

@group(1) @binding(0) var<uniform> u: IceUniforms;
@group(1) @binding(1) var state_in: texture_2d<f32>;
@group(1) @binding(2) var state_out: texture_storage_2d<rgba32float, write>;
// Half the heightfield's cells each way. x: downward acceleration; y: the
// running mean of the wind speed squared, 0 until the first frame.
@group(1) @binding(3) var<storage, read_write> pressure: array<vec2<f32>>;
@group(1) @binding(4) var height_out: texture_storage_2d<r32float, write>;

// The world (X, Z) at the middle of cell `i` of a grid of `n` cells.
fn cell_centre(i: vec2<u32>, n: vec2<u32>) -> vec2<f32> {
    return u.lake_map.xy + (vec2<f32>(i) + 0.5) / vec2<f32>(n) * u.lake_map.zw;
}

fn on_lake(xz: vec2<f32>) -> bool {
    return ground_at(xz).y < 0.0;
}

fn force_size() -> vec2<u32> {
    return textureDimensions(state_in) / 2u;
}

@compute @workgroup_size(8, 8)
fn force(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = force_size();
    if (any(id.xy >= n)) {
        return;
    }
    let xz = cell_centre(id.xy, n);
    let k = id.y * n.x + id.x;
    if (!on_lake(xz)) {
        pressure[k] = vec2<f32>(0.0);
        return;
    }
    let v = wind(vec3<f32>(xz.x, ground_at(xz).x, xz.y), u.force.w);
    let square = dot(v, v);
    var mean = pressure[k].y;
    mean = select(mean + (square - mean) * u.force.z, square, mean <= 0.0);
    // Only the fluctuation: a steady flow doesn't hold the ice down.
    pressure[k] = vec2<f32>(u.force.y * (square - mean), mean);
}

fn pressure_at(xz: vec2<f32>) -> f32 {
    let n = vec2<i32>(force_size());
    let uv = (xz - u.lake_map.xy) / u.lake_map.zw;
    let p = clamp(uv * vec2<f32>(n) - 0.5, vec2<f32>(0.0), vec2<f32>(n - 1));
    let i = vec2<i32>(p);
    let j = min(i + 1, n - 1);
    let f = p - vec2<f32>(i);
    let near = mix(pressure[i.y * n.x + i.x].x, pressure[i.y * n.x + j.x].x, f.x);
    let far = mix(pressure[j.y * n.x + i.x].x, pressure[j.y * n.x + j.x].x, f.x);
    return mix(near, far, f.y);
}

fn state_at(i: vec2<i32>) -> vec2<f32> {
    let dims = vec2<i32>(textureDimensions(state_in));
    return textureLoad(state_in, clamp(i, vec2<i32>(0), dims - 1), 0).xy;
}

// One timestep, semi-implicit Euler: the speed first, then the height from it.
@compute @workgroup_size(8, 8)
fn step(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = textureDimensions(state_in);
    if (any(id.xy >= n)) {
        return;
    }
    let i = vec2<i32>(id.xy);
    let xz = cell_centre(id.xy, n);
    // Held at zero off the lake: the shore pins the ice.
    if (!on_lake(xz)) {
        textureStore(state_out, i, vec4<f32>(0.0));
        return;
    }
    let cell = u.lake_map.zw / vec2<f32>(n);
    let inv = 1.0 / (cell * cell);
    let here = state_at(i);
    let west = state_at(i - vec2<i32>(1, 0));
    let east = state_at(i + vec2<i32>(1, 0));
    let north = state_at(i - vec2<i32>(0, 1));
    let south = state_at(i + vec2<i32>(0, 1));
    let laplacian = (west + east - 2.0 * here) * inv.x + (north + south - 2.0 * here) * inv.y;

    let dt = u.wave.x;
    let c = u.wave.y;
    let pull = c * c * laplacian.x + u.wave.w * laplacian.y - u.force.x * here.x - pressure_at(xz);
    // The damping is implicit, so it can't overshoot.
    let speed = (here.y + dt * pull) / (1.0 + dt * u.wave.z);
    let limit = u.draw.y / max(u.draw.x, 1e-3);
    let height = clamp(here.x + dt * speed, -limit, limit);
    textureStore(state_out, i, vec4<f32>(height, speed, 0.0, 0.0));
}

// Cracks: a sharp ring of downward speed around each kick, so the ice dips first.
@compute @workgroup_size(8, 8)
fn kick(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = textureDimensions(state_in);
    if (any(id.xy >= n)) {
        return;
    }
    let i = vec2<i32>(id.xy);
    var s = state_at(i);
    let xz = cell_centre(id.xy, n);
    if (on_lake(xz)) {
        let count = min(u32(u.draw.z), 4u);
        for (var k = 0u; k < count; k++) {
            let kick = u.kicks[k];
            let radius = max(kick.z, 0.1);
            let off = (distance(xz, kick.xy) - radius) / (u.draw.w * radius);
            s.y -= kick.w * exp(-off * off);
        }
    }
    textureStore(state_out, i, vec4<f32>(s, 0.0, 0.0));
}

@compute @workgroup_size(8, 8)
fn publish(@builtin(global_invocation_id) id: vec3<u32>) {
    if (any(id.xy >= textureDimensions(state_in))) {
        return;
    }
    let i = vec2<i32>(id.xy);
    let height = clamp(state_at(i).x * u.draw.x, -u.draw.y, u.draw.y);
    textureStore(height_out, i, vec4<f32>(height, 0.0, 0.0, 0.0));
}

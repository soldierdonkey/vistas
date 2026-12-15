// Noise and the one wind field (wind). Every shader that feels the wind is
// concatenated after this file and calls `wind(pos, t)`: the particles, the
// ice and the readback, so the trails show what the ice does.

// The strengths, sizes and speeds are in `WindUniforms`, from `Params`. The
// other numbers here define the shape of the field: the noise and its hash, the
// octaves, and the profile of a gust.

const IMPULSE_SLOTS: u32 = 32u;

struct Impulse {
    // xy: where on the ground (world X, Z); zw: added velocity at its centre, m/s.
    at_push: vec4<f32>,
    // x: the time it was dropped, in seconds.
    born: vec4<f32>,
};

// Must match `WindUniforms` in src/sim/wind.rs.
struct WindUniforms {
    // xy: unit direction of the base flow (world X, Z); z: its speed, m/s.
    base: vec4<f32>,
    // x: strength, relative to the base speed; y: eddy size, m;
    // z: how fast the eddies change, in eddies per second; w: vertical share.
    turbulence: vec4<f32>,
    // x: strength; y: gust size, m; z: speed of the gust fronts, m/s.
    gust: vec4<f32>,
    // x: cap, as a share of the local wind; y: impulse radius, m;
    // z: decay time, s; w: spread, radii per second.
    stir: vec4<f32>,
    // x: height over which stirring fades, m; y: share of an opposing push turned into eddies.
    stir_shape: vec4<f32>,
    // x: the run's seed.
    seed: vec4<u32>,
    // The ground rectangle `wind_ground` covers: xy min, zw max (world X, Z).
    domain: vec4<f32>,
    // x: height over which the flow stops following the terrain, m;
    // y: share of the speed the forest takes away; z: eddies in the forest,
    // relative to the base speed; w: their size, m.
    terrain: vec4<f32>,
    impulses: array<Impulse, IMPULSE_SLOTS>,
};

@group(0) @binding(0) var<uniform> wind_u: WindUniforms;
// Spread over `domain` edge to edge. x: ground height; y: signed distance to
// the shoreline, negative on the lake; z: height of the treetops above the
// ground; w: how wooded it is, 0–1.
@group(0) @binding(1) var wind_ground: texture_2d<f32>;

// Bilinear, clamped to the edges.
fn ground_at(xz: vec2<f32>) -> vec4<f32> {
    let dims = vec2<i32>(textureDimensions(wind_ground));
    let uv = (xz - wind_u.domain.xy) / (wind_u.domain.zw - wind_u.domain.xy);
    let p = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)) * vec2<f32>(dims - 1);
    let i = vec2<i32>(p);
    let j = min(i + 1, dims - 1);
    let f = p - vec2<f32>(i);
    let near = mix(textureLoad(wind_ground, i, 0), textureLoad(wind_ground, vec2<i32>(j.x, i.y), 0), f.x);
    let far = mix(textureLoad(wind_ground, vec2<i32>(i.x, j.y), 0), textureLoad(wind_ground, j, 0), f.x);
    return mix(near, far, f.y);
}

// The vertical speed that keeps air moving at `v` (world X, Z) at its height
// above the slope under `pos`; less and less the higher it is.
fn terrain_rise(pos: vec3<f32>, above: f32, v: vec2<f32>) -> f32 {
    let e = 1.5;
    let slope = vec2<f32>(
        ground_at(pos.xz + vec2<f32>(e, 0.0)).x - ground_at(pos.xz - vec2<f32>(e, 0.0)).x,
        ground_at(pos.xz + vec2<f32>(0.0, e)).x - ground_at(pos.xz - vec2<f32>(0.0, e)).x,
    ) / (2.0 * e);
    let h = above / max(wind_u.terrain.x, 0.1);
    return dot(v, slope) * exp(-h * h);
}

// A lattice value in [-1, 1).
fn hash_lattice(cell: vec3<i32>, seed: u32) -> f32 {
    let c = bitcast<vec3<u32>>(cell);
    var h = (c.x * 0x8da6b343u) ^ (c.y * 0xd8163841u) ^ (c.z * 0xcb1ab31fu) ^ seed;
    h = h * 747796405u + 2891336453u;
    h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    h = (h >> 22u) ^ h;
    return f32(h >> 8u) / 8388608.0 - 1.0;
}

// Smooth value noise in [-1, 1] (x) and its gradient (yzw).
fn noise_grad(p: vec3<f32>, seed: u32) -> vec4<f32> {
    let cell = vec3<i32>(floor(p));
    let f = p - floor(p);
    let w = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let dw = 30.0 * f * f * (f * (f - 2.0) + 1.0);

    let a = hash_lattice(cell + vec3<i32>(0, 0, 0), seed);
    let b = hash_lattice(cell + vec3<i32>(1, 0, 0), seed);
    let c = hash_lattice(cell + vec3<i32>(0, 1, 0), seed);
    let d = hash_lattice(cell + vec3<i32>(1, 1, 0), seed);
    let e = hash_lattice(cell + vec3<i32>(0, 0, 1), seed);
    let g = hash_lattice(cell + vec3<i32>(1, 0, 1), seed);
    let h = hash_lattice(cell + vec3<i32>(0, 1, 1), seed);
    let i = hash_lattice(cell + vec3<i32>(1, 1, 1), seed);

    let k1 = b - a;
    let k2 = c - a;
    let k3 = e - a;
    let k4 = a - b - c + d;
    let k5 = a - c - e + h;
    let k6 = a - b - e + g;
    let k7 = -a + b + c - d + e - g - h + i;

    let value = a + k1 * w.x + k2 * w.y + k3 * w.z + k4 * w.x * w.y + k5 * w.y * w.z
        + k6 * w.z * w.x + k7 * w.x * w.y * w.z;
    let gradient = dw * vec3<f32>(
        k1 + k4 * w.y + k6 * w.z + k7 * w.y * w.z,
        k2 + k5 * w.z + k4 * w.x + k7 * w.z * w.x,
        k3 + k6 * w.x + k5 * w.y + k7 * w.x * w.y,
    );
    return vec4<f32>(value, gradient);
}

// The curl of three noise potentials: a swirling field with no sources or sinks.
fn curl_noise(p: vec3<f32>, seed: u32) -> vec3<f32> {
    let x = noise_grad(p, seed ^ 0x1f3a5c79u).yzw;
    let y = noise_grad(p, seed ^ 0x9e3779b9u).yzw;
    let z = noise_grad(p, seed ^ 0x6a09e667u).yzw;
    return vec3<f32>(z.y - y.z, x.z - z.x, y.x - x.y);
}

// The wind with nobody stirring it, in m/s: the base flow, curl-noise eddies
// carried along with it, and gusts that travel downwind. It is slowed and
// broken up among the trees, and follows the slope of the ground.
fn wind_autonomous(pos: vec3<f32>, t: f32) -> vec3<f32> {
    let dir = wind_u.base.xy;
    let speed = wind_u.base.z;
    let seed = wind_u.seed.x;
    let base = vec3<f32>(dir.x, 0.0, dir.y) * speed;

    let size = max(wind_u.turbulence.y, 0.1);
    let p = (pos - base * t) / size + vec3<f32>(0.0, wind_u.turbulence.z * t, 0.0);
    var eddy = curl_noise(p, seed) + 0.5 * curl_noise(p * 2.3, seed ^ 0x5bd1e995u);
    eddy.y *= wind_u.turbulence.w;
    eddy *= wind_u.turbulence.x * speed * 0.6;

    let gust_size = max(wind_u.gust.y, 0.1);
    let along = dot(pos.xz, dir) - wind_u.gust.z * t;
    let across = dot(pos.xz, vec2<f32>(-dir.y, dir.x));
    let g = noise_grad(vec3<f32>(along / gust_size, across / (1.5 * gust_size), 0.07 * t), seed ^ 0x2545f491u).x;
    // Mostly a slight lull, with proud gusts.
    let envelope = max(1.0 + wind_u.gust.x * (smoothstep(-0.05, 0.6, g) - 0.25), 0.0);

    var v = (base + eddy) * envelope;
    let ground = ground_at(pos.xz);
    let above = max(pos.y - ground.x, 0.0);
    // Full drag up to most of the treetops' height, none above them.
    let top = max(ground.z, 0.1);
    let wooded = ground.w * (1.0 - smoothstep(0.6 * top, top, above));
    if (wooded > 0.0) {
        v *= 1.0 - clamp(wind_u.terrain.y, 0.0, 1.0) * wooded;
        let q = pos / max(wind_u.terrain.w, 0.1) + vec3<f32>(0.0, t, 0.0);
        v += curl_noise(q, seed ^ 0x3c6ef372u) * (wind_u.terrain.z * speed * 0.6 * wooded * envelope);
    }
    v.y += terrain_rise(pos, above, v.xz);
    return v;
}

// What stirring adds at `pos` to the autonomous wind `wind_here`. It never
// opposes that wind, so it can only add energy, and it is at most `stir.x` of
// its speed (decisions: Q11).
fn wind_stir(pos: vec3<f32>, t: f32, wind_here: vec3<f32>) -> vec3<f32> {
    let speed = length(wind_here);
    if (speed < 1e-4) {
        return vec3<f32>(0.0);
    }
    let radius = max(wind_u.stir.y, 0.1);
    var push = vec2<f32>(0.0);
    for (var i = 0u; i < IMPULSE_SLOTS; i++) {
        let impulse = wind_u.impulses[i];
        let age = t - impulse.born.x;
        if (age < 0.0 || all(impulse.at_push.zw == vec2<f32>(0.0))) {
            continue;
        }
        let r = radius * (1.0 + wind_u.stir.w * age);
        let d = (pos.xz - impulse.at_push.xy) / r;
        push += impulse.at_push.zw * exp(-dot(d, d) - age / max(wind_u.stir.z, 0.01));
    }
    let above = max(pos.y - ground_at(pos.xz).x, 0.0);
    let h = above / max(wind_u.stir_shape.x, 0.1);
    push *= exp(-h * h);
    var stir = vec3<f32>(push.x, terrain_rise(pos, above, push), push.y);

    let ahead = wind_here / speed;
    let along = dot(stir, ahead);
    if (along < 0.0) {
        // The opposing part becomes eddies across the wind.
        stir -= ahead * along;
        var eddy = curl_noise(pos / (0.6 * radius) + vec3<f32>(0.0, 1.5 * t, 0.0), wind_u.seed.x ^ 0x27d4eb2fu);
        eddy -= ahead * dot(eddy, ahead);
        stir += eddy / max(length(eddy), 1e-4) * (-along * wind_u.stir_shape.y);
    }

    let limit = max(wind_u.stir.x, 0.0) * speed;
    let size = length(stir);
    if (size > limit) {
        stir *= limit / size;
    }
    return stir;
}

// The wind at a world position and time, in m/s.
fn wind(pos: vec3<f32>, t: f32) -> vec3<f32> {
    let autonomous = wind_autonomous(pos, t);
    return autonomous + wind_stir(pos, t, autonomous);
}

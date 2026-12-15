// The particles (wind), concatenated after common.wgsl. What is tuned comes in
// `ParticleUniforms`; the numbers below shape the random spread of lives,
// heights and hops.
//
// One dispatch advects
// every particle through `wind()`, records its trail, and writes the trail as
// line-renderer segments, with no CPU readback.

// Particle::kind.
const SKIMMING: u32 = 1u;

struct Particle {
    pos: vec3<f32>,
    age: f32,
    life: f32,
    kind: u32,
};

// Must match `ParticleUniforms` in src/sim/particles.rs.
struct ParticleUniforms {
    // The ground rectangle the particles live in: xy min, zw max (world X, Z).
    domain: vec4<f32>,
    // x: seconds since the last frame; y: time; z: tallest spawn height, m; w: edge fade, m.
    step: vec4<f32>,
    // x: mean lifetime, s; y: fade in and out, s; z: trail fade exponent; w: speed glow exponent.
    life: vec4<f32>,
    // x: skim height, m; y: hop height over snow, m; z: share of skimming particles;
    // w: share of that hop on the ice.
    shape: vec4<f32>,
    // x: particles; y: trail points each; z: the ring slot of the newest point; w: frame.
    counts: vec4<u32>,
    // x: the run's seed; y: the segment material; z: the segment flags.
    extra: vec4<u32>,
    // The rectangle `ice_height` covers: xy the corner, zw the size (world X, Z).
    lake_map: vec4<f32>,
};

@group(1) @binding(0) var<uniform> u: ParticleUniforms;
@group(1) @binding(1) var<storage, read_write> particles: array<Particle>;
// counts.y points per particle; w is the wind speed there relative to the base speed.
@group(1) @binding(2) var<storage, read_write> trails: array<vec4<f32>>;
@group(1) @binding(3) var<storage, read_write> segments: array<Segment>;
// The drawn height of the ice in metres, from ice.wgsl; 0 off the lake.
@group(1) @binding(4) var ice_height: texture_2d<f32>;

// The ground under a particle, the moving ice included.
fn surface(xz: vec2<f32>) -> f32 {
    return ground_at(xz).x + lake_sample(ice_height, u.lake_map, xz);
}

// Uniform in [0, 1), advancing `state`.
fn random(state: ptr<function, u32>) -> f32 {
    *state = *state * 747796405u + 2891336453u;
    let s = *state;
    var h = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    h = (h >> 22u) ^ h;
    return f32(h >> 8u) / 16777216.0;
}

// The height of a skimming particle at `xz`.
fn skim_height(xz: vec2<f32>, t: f32) -> f32 {
    let g = ground_at(xz);
    let hop = select(u.shape.y, u.shape.y * u.shape.w, g.y < 0.0);
    let bounce = noise_grad(vec3<f32>(xz * 0.35, 1.3 * t), u.extra.x).x;
    return surface(xz) + u.shape.x + hop * max(bounce, 0.0);
}

// A new life. `upwind`: it left the ground rectangle, so it re-enters where the
// flow does; otherwise its time was up and it reappears anywhere, so the
// density stays even.
fn respawn(p: Particle, upwind: bool, rng: ptr<function, u32>) -> Particle {
    var out = p;
    let size = u.domain.zw - u.domain.xy;
    var xz = u.domain.xy + size * vec2<f32>(random(rng), random(rng));
    if (upwind) {
        let dir = wind_u.base.xy;
        // Pick an edge in proportion to the air flowing in through it.
        let through_x = abs(dir.x) * size.y;
        let through_z = abs(dir.y) * size.x;
        if (random(rng) * (through_x + through_z) < through_x) {
            xz.x = select(u.domain.z, u.domain.x, dir.x > 0.0);
        } else {
            xz.y = select(u.domain.w, u.domain.y, dir.y > 0.0);
        }
    }
    out.age = 0.0;
    out.life = u.life.x * (0.6 + 0.8 * random(rng));
    // Squared: thicker near the ground.
    let h = random(rng);
    var y = surface(xz) + u.shape.x + h * h * u.step.z;
    if (out.kind == SKIMMING) {
        y = skim_height(xz, u.step.y);
    }
    out.pos = vec3<f32>(xz.x, y, xz.y);
    return out;
}

@compute @workgroup_size(64)
fn advect(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    let count = u.counts.x;
    if (i >= count) {
        return;
    }
    let length_ = u.counts.y;
    let head = u.counts.z;
    let dt = u.step.x;
    let t = u.step.y;
    var rng = (i * 0x9e3779b9u) ^ (u.counts.w * 0x85ebca6bu) ^ u.extra.x;

    var p = particles[i];
    let v = wind(p.pos, t);
    p.pos += v * dt;
    p.age += dt;
    if (p.kind == SKIMMING) {
        p.pos.y = skim_height(p.pos.xz, t);
    } else {
        let floor_ = surface(p.pos.xz);
        p.pos.y = clamp(p.pos.y, floor_ + u.shape.x, floor_ + 1.5 * u.step.z);
    }

    let outside = any(p.pos.xz < u.domain.xy) || any(p.pos.xz > u.domain.zw);
    var reborn = false;
    if (outside || p.age >= p.life) {
        p = respawn(p, outside, &rng);
        reborn = true;
    }
    particles[i] = p;

    let gusting = length(v.xz) / max(wind_u.base.z, 0.1);
    let point = vec4<f32>(p.pos, gusting);
    let base = i * length_;
    if (reborn) {
        // The whole trail starts here, so nothing streaks across the scene.
        for (var k = 0u; k < length_; k++) {
            trails[base + k] = point;
        }
    } else {
        trails[base + head] = point;
    }

    let fade_time = max(u.life.y, 1e-3);
    let alive = clamp(min(p.age, p.life - p.age) / fade_time, 0.0, 1.0);
    let inland = min(p.pos.xz - u.domain.xy, u.domain.zw - p.pos.xz);
    let edge = clamp(min(inland.x, inland.y) / max(u.step.w, 1e-3), 0.0, 1.0);

    let pieces = length_ - 1u;
    var newer = trails[base + head];
    for (var k = 0u; k < pieces; k++) {
        let older = trails[base + (head + length_ - k - 1u) % length_];
        let along = 1.0 - (f32(k) + 0.5) / f32(pieces);
        var s: Segment;
        s.ax = newer.x;
        s.ay = newer.y;
        s.az = newer.z;
        s.material = u.extra.y;
        s.bx = older.x;
        s.by = older.y;
        s.bz = older.z;
        s.flags = u.extra.z;
        s.intensity = alive * edge * pow(along, u.life.z) * pow(max(newer.w, 0.0), u.life.w);
        s.width = 1.0;
        segments[i * pieces + k] = s;
        newer = older;
    }
}

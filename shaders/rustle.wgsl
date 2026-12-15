// The trees' motion in the wind and the snow they shed (scenery), concatenated
// after common.wgsl: `sway` leans each treetop with the wind there, and `fall`
// moves the snow flecks and writes them as line-renderer dots.

struct Fleck {
    pos: vec3<f32>,
    // Negative until it lets go of its branch.
    age: f32,
    vel: vec3<f32>,
    // 0: no fleck.
    life: f32,
};

// Must match `RustleUniforms` in src/sim/rustle.rs.
struct RustleUniforms {
    // x: seconds since the last frame; y: time; z: sway per m/s of wind, m;
    // w: time the sway takes to follow the wind, s.
    step: vec4<f32>,
    // x: most a treetop sways, m; y: share by which it bobs about its lean;
    // z, w: the slowest and fastest bob, rad/s.
    sway: vec4<f32>,
    // x: fall speed, m/s; y: time a fleck takes to take up the wind, s.
    fleck: vec4<f32>,
    // x: trees; y: flecks; z: the segment material.
    counts: vec4<u32>,
};

@group(1) @binding(0) var<uniform> u: RustleUniforms;
// Each tree: xyz its foot, w its height.
@group(1) @binding(1) var<storage, read> trees: array<vec4<f32>>;
// Each tree's sway so far (xy), before the bob.
@group(1) @binding(2) var<storage, read_write> leans: array<vec4<f32>>;
// Row 0 of `tree_map` in sway.wgsl.
@group(1) @binding(3) var sway_row: texture_storage_2d<rgba32float, write>;
@group(1) @binding(4) var<storage, read_write> flecks: array<Fleck>;
@group(1) @binding(5) var<storage, read_write> segments: array<Segment>;

@compute @workgroup_size(64)
fn sway(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= u.counts.x) {
        return;
    }
    let tree = trees[i];
    let t = u.step.y;
    // At the treetop, above what the forest takes away.
    let v = wind(tree.xyz + vec3<f32>(0.0, tree.w, 0.0), t).xz;
    var target_ = v * u.step.z;
    let far = length(target_);
    if (far > u.sway.x) {
        target_ *= u.sway.x / far;
    }
    let follow = 1.0 - exp(-u.step.x / max(u.step.w, 0.01));
    let lean = mix(leans[i].xy, target_, follow);
    leans[i] = vec4<f32>(lean, 0.0, 0.0);
    // Each tree swings about its lean in its own time.
    let bob = 1.0 + u.sway.y * sin(t * mix(u.sway.z, u.sway.w, fract(f32(i) * 0.618)) + f32(i) * 2.4);
    textureStore(sway_row, vec2<i32>(i32(i), 0), vec4<f32>(lean * bob, 0.0, 0.0));
}

@compute @workgroup_size(64)
fn fall(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= u.counts.y) {
        return;
    }
    var f = flecks[i];
    let dt = u.step.x;
    var shown = 0.0;
    if (f.life > 0.0) {
        f.age += dt;
        if (f.age > 0.0) {
            let air = wind(f.pos, u.step.y) - vec3<f32>(0.0, u.fleck.x, 0.0);
            f.vel = mix(f.vel, air, 1.0 - exp(-dt / max(u.fleck.y, 0.01)));
            f.pos += f.vel * dt;
            shown = clamp(min(f.age / 0.1, (f.life - f.age) / (0.4 * f.life)), 0.0, 1.0);
        }
        if (f.age >= f.life || f.pos.y <= ground_at(f.pos.xz).x) {
            f.life = 0.0;
            shown = 0.0;
        }
        flecks[i] = f;
    }
    var s: Segment;
    s.ax = f.pos.x;
    s.ay = f.pos.y;
    s.az = f.pos.z;
    s.material = u.counts.z;
    s.bx = f.pos.x;
    s.by = f.pos.y;
    s.bz = f.pos.z;
    s.intensity = shown;
    s.width = select(0.0, 1.0, shown > 0.0);
    segments[i] = s;
}

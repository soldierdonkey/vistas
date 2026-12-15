// How the trees move (scenery), concatenated after lines.wgsl and
// occluder.wgsl so lines and occluders move as one.

// Occluder vertices in each tree, as `Tree::draw` adds them (src/scene/trees.rs).
const TREE_VERTICES: u32 = 90u;
// The numbers in `moved_with_tree` mix the three axes of the shiver so that no
// two branch tips move alike; its reach and speed are in `Params::rustle`.

// One column per tree. Rows: 0, xy the treetop's sway along world X and Z in m
// (written by rustle.wgsl); 1, x how hard it shakes, 0-1; 2, xyz the foot and
// w the height; 3, xy the tip's lean and z the reach of the lowest branches.
@group(0) @binding(3) var tree_map: texture_2d<f32>;

// Where `p`, a point of tree `tree` at rest, moves to. `shake` is x: the time,
// y: how far a branch tip shivers in m, z: how often, per second.
fn moved_with_tree(p: vec3<f32>, tree: u32, shake: vec3<f32>) -> vec3<f32> {
    let column = i32(tree);
    let sway = textureLoad(tree_map, vec2<i32>(column, 0), 0).xy;
    let strength = textureLoad(tree_map, vec2<i32>(column, 1), 0).x;
    let foot = textureLoad(tree_map, vec2<i32>(column, 2), 0);
    let form = textureLoad(tree_map, vec2<i32>(column, 3), 0);
    let h = clamp((p.y - foot.y) / max(foot.w, 0.1), 0.0, 1.0);
    // The foot stands still and the top moves most.
    var out = p + vec3<f32>(sway.x, 0.0, sway.y) * h * h;
    if (strength > 0.0) {
        // Branch tips shiver out of step; the trunk hardly moves.
        let reach = clamp(length(p.xz - foot.xz - form.xy * h) / max(form.z, 0.1), 0.0, 1.0);
        let phase = dot(p, vec3<f32>(5.3, 3.1, 4.7));
        let w = 6.2831853 * shake.z * shake.x;
        let shiver = vec3<f32>(sin(w + phase), 0.7 * sin(1.31 * w + 2.3 * phase), sin(0.83 * w + 1.7 * phase));
        out += shiver * (strength * shake.y * reach);
    }
    return out;
}

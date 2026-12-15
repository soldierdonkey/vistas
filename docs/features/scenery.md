# scenery

The fixed parts of the scene: the lake outline and ice grid, both shores with snow drifts and the wooded slope, the conifers, and the levelling staff that serves as the target. The conifers sway with the wind and rustle when clicked. Built in M2. The tripod and instrument are in [instrument](instrument.md).

## Files

- `src/scene/mod.rs`: `Scene::build` (segments, occluders, SDF, `GroundMap` and camera bounds from `Params::layout`), `Rng`, `noise`
- `src/scene/lake.rs`: `Lake` and `Sdf`, the ice grid and the shoreline
- `src/scene/shore.rs`: `Ground`, the snow grid, the slope and the ground occluder
- `src/scene/trees.rs`: procedural conifers, their placement and occluders
- `src/scene/target.rs`: `Staff`, the levelling staff and its aim mark
- `shaders/lines.wgsl`: the shoreline fade and the ice displacement ([line-renderer](line-renderer.md))
- `src/sim/rustle.rs`: `pick`, `Shake` and `Rustle` (the trees' motion and the snow flecks)
- `shaders/rustle.wgsl`: the compute passes that sway the trees and move the flecks
- `shaders/sway.wgsl`: `moved_with_tree`, shared by `lines.wgsl` and `shaders/occluder.wgsl`
- `src/gpu/renderer.rs`: hands a click off the ice to the trees
- `src/params.rs`: `Layout` and the scene's materials

## How it works

Placement follows the [composition](../vision.md#composition). `Scene::build(&Layout)` makes everything on the CPU: line segments, one occluder mesh, the lake's SDF and the camera's bounds. `Renderer` rebuilds it only when `Params` changes, so a `tunables.ron` edit moves things live. Randomness comes from `Rng` (SplitMix64) with the scenery's fixed seed, one stream per purpose, so the composition is the same every launch ([decisions](../decisions.md): Q16). Values that would crash or exhaust memory are clamped (`sanitized`).

The lake is centred on the origin. The tripod (`tripod_inset` in from the near shore) and the staff (`staff_setback` back from the far shore) both stand on x = 0, so the beam runs along −Z. Both are placed from the actual shoreline, noise included.

### Lake

- **Outline:** an ellipse of `lake_width` × `lake_length`, its radius varied by four low harmonics (`shore_noise`).
- **SDF:** the signed distance to the outline, negative on the lake, on 0.75 m texels, padded 6 m past the outline. It's uploaded as an `R32Float` texture and sampled bilinearly by hand (`lake_sample`, mirrored by `Sdf::sample`).
- **Ice grid:** lines along X and Z every `ice_cell`, cut into pieces of at most `ice_step` so the [ice](ice.md) heightfield can bend them. Pieces wholly off the lake are skipped. The shader fades the rest out over `shore_fade` metres inside the shoreline.
- **Shoreline:** the SDF's zero contour by marching squares, drawn brighter. It lies on the ground surface, so the snow never covers it.

### Shores, snow and slope

- `Ground` is one height grid over the whole ground rectangle: the lake's box plus `side_margin`, `near_margin` and `far_margin`. Snow lines run along its edges, cut where they reach the lake. Its surface is an occluder of its own (`Scene::surface`), under snow and ice alike, so lines and surface always agree. Each cell is cut into smaller triangles lying on its own two, so the shape is unchanged and the [ice](ice.md) can bend it.
- **Drifts** are value noise, squared, up to `drift_height`, baked into the vertices. They build up over 9 m from the shore, and the lake itself is flat.
- **Slope:** from `slope_start` metres past the far shore the ground rises to about `slope_height` at the far edge, with uneven bumps. It backstops upward misses ([decisions](../decisions.md): Q24).
- The snow fades toward the sides and the near edge, so it doesn't end in a hard line.

### Trees

- A trunk line and six whorls, each a shallow cone of seven branches with a ragged skirt. The branches lie on the cone's surface, and the cone is its occluder: near branches show and far ones are hidden. Canopies reach low (Q24). Trunks have no occluder of their own; the cones cover them.
- **Placement:** a jittered 2.4 m grid from the far edge to about 70% of the way to the far shore's middle, at least 2 m from the water, then a random `tree_count` of those. Height, width, lean and rotation vary.
- A tree is rejected if it would stand between the camera and the staff, reach into the line from the lens to the vane, or crowd the staff's foot.

### Motion

The tree geometry is built once and never rewritten. Each segment of a tree carries its tree's number in `Segment::flags` (from `TREE_SHIFT` up), and the trees' cones are their own occluder mesh (`Scene::tree_occluders`), `TREE_VERTICES` to a tree in order. `moved_with_tree` in `sway.wgsl` moves both, so lines and occluders stay together. It reads the tree map, a texture with one column per tree: sway, shake strength, foot and height, lean and reach.

- **Sway:** the `sway` pass in `rustle.wgsl` samples the shared [wind](wind.md) field (stirring included) at each treetop. The top leans `rustle.sway` metres per m/s, at most `max_sway`, follows the wind over `sway_smoothing` seconds and swings a little about that lean, each tree in its own time. The offset grows with height squared, so the foot stands still.
- **Picking:** a click the ice doesn't take (`Cracks::click` returns false) goes to `rustle::pick`. It reaches every tree whose crown, the line up its middle on screen, is within `rustle.radius` of the click (never less than `min_radius` logical pixels), hardest at the click and fading outward. A click near no tree does nothing.
- **Shake:** `Shake::at` rises in 0.08 s and dies to nothing after `rustle.time`. Branch tips shiver out of step, by their position, and the trunk hardly moves. Clicking a rustling tree starts it again, no weaker than before and never above full.
- **Snow flecks:** each picked tree sheds up to `rustle.flecks` from its branches, into a ring of 2048. The `fall` pass lets each drop at `fleck_fall`, takes it along with the wind, ends it at the ground, and writes it as a dot in the `fleck` material. The pass and the draw are skipped when none is in the air.

The rustle is heard through [audio](audio.md). The [beam](beam.md) is cast against the trees where they stand at rest.

### Target

- **Staff:** 3.2 m × `staff_scale`, facing +Z (the instrument): the rod's two edges, its top, and graduations every 0.5 m, no numerals. A box occluder.
- **Vane:** radius 0.12 m × `vane_scale`, its centre `vane_height` above the staff's foot. A circle, two diameters, and hatched quadrants in turn red and white (Q20). A disc occluder. `Staff::vane_centre` is what the instrument aims at and where the [beam](beam.md)'s optional forbidden radius is centred.

### Framing

The camera fits the box around the whole ground and the highest occluder ([app-shell](app-shell.md)). At 1920 × 1080 the vane is about 22 × 28 px and the tripod about 60 px tall.

## Config / tunables

`Params::layout` (`Layout`) and `Palette`, both in `src/params.rs`. `tripod_inset` and `instrument_scale` are in [instrument](instrument.md#config--tunables).

| Key | File | Default | Effect |
| --- | --- | --- | --- |
| `layout.lake_width` | `src/params.rs` | 42.0 | Lake width along X (m) |
| `layout.lake_length` | `src/params.rs` | 68.0 | Lake length along Z (m) |
| `layout.shore_noise` | `src/params.rs` | 0.07 | Outline noise, fraction of the radius |
| `layout.side_margin` | `src/params.rs` | 9.0 | Snow beyond the lake on each side (m) |
| `layout.near_margin` | `src/params.rs` | 8.0 | Snow beyond the near shore (m) |
| `layout.far_margin` | `src/params.rs` | 28.0 | Ground beyond the far shore (m) |
| `layout.ice_cell` | `src/params.rs` | 2.5 | Ice grid spacing (m) |
| `layout.snow_cell` | `src/params.rs` | 3.0 | Snow grid spacing (m) |
| `layout.drift_height` | `src/params.rs` | 1.3 | Tallest drifts (m) |
| `layout.slope_start` | `src/params.rs` | 8.0 | Distance past the far shore where the slope starts (m) |
| `layout.slope_height` | `src/params.rs` | 16.0 | Slope height at the far edge (m) |
| `layout.tree_count` | `src/params.rs` | 170 | Number of conifers |
| `layout.tree_height` | `src/params.rs` | 7.5 | Mean tree height (m) |
| `layout.staff_setback` | `src/params.rs` | 3.0 | Staff behind the far shoreline (m) |
| `layout.staff_scale` | `src/params.rs` | 2.5 | Staff size relative to life |
| `layout.vane_scale` | `src/params.rs` | 9.0 | Vane size relative to life |
| `layout.vane_height` | `src/params.rs` | 5.6 | Vane centre above the staff's foot (m) |
| `lines.ice` | `src/params.rs` | colour `[0.25, 0.55, 1.0]`, intensity 0.24, width 1.0 | The ice grid |
| `lines.snow` | `src/params.rs` | colour `[0.62, 0.68, 0.82]`, intensity 0.16, width 1.0 | Snow grids and slope |
| `lines.shoreline` | `src/params.rs` | colour `[0.60, 0.82, 1.0]`, intensity 0.6, width 1.3 | The shoreline contour |
| `lines.tree` | `src/params.rs` | colour `[0.22, 0.62, 0.48]`, intensity 0.13, width 1.0 | Conifers |
| `lines.staff` | `src/params.rs` | colour `[1.0, 0.90, 0.68]`, intensity 0.7, width 1.0 | Staff and graduations |
| `lines.vane_red` | `src/params.rs` | colour `[1.0, 0.02, 0.01]`, intensity 1.6, width 1.2 | Red quadrants |
| `lines.vane_white` | `src/params.rs` | colour `[1.0, 0.96, 0.92]`, intensity 0.75, width 1.0 | White quadrants, outline and the spirit bubble |
| `rustle.radius` | `src/params.rs` | 3.0 | A click reaches the crowns this close to it on screen (m) |
| `rustle.min_radius` | `src/params.rs` | 22.0 | The least that reach is, in logical pixels |
| `rustle.time` | `src/params.rs` | 1.5 | Time a shake takes to die away (s) |
| `rustle.sway` | `src/params.rs` | 0.05 | Treetop lean per m/s of wind (m) |
| `rustle.sway_smoothing` | `src/params.rs` | 0.7 | Time the lean takes to follow the wind (s) |
| `rustle.max_sway` | `src/params.rs` | 0.7 | Most a treetop leans (m) |
| `rustle.bob` | `src/params.rs` | 0.35 | Share by which a tree swings about its lean |
| `rustle.shake` | `src/params.rs` | 0.45 | How far a branch tip shivers (m) |
| `rustle.shake_hz` | `src/params.rs` | 1.2 | Shivers a second |
| `rustle.flecks` | `src/params.rs` | 40 | Flecks a tree sheds at full strength |
| `rustle.fleck_life` | `src/params.rs` | 2.5 | Mean time a fleck lasts (s) |
| `rustle.fleck_fall` | `src/params.rs` | 1.4 | A fleck's fall through the air (m/s) |
| `rustle.fleck_drag` | `src/params.rs` | 0.6 | Time a fleck takes to take up the wind (s) |
| `lines.fleck` | `src/params.rs` | colour `[0.88, 0.94, 1.0]`, intensity 0.6, width 1.5 | The falling snow |
| `shore_fade` | `src/params.rs` | 2.0 | Width of the ice grid's fade at the shoreline (m) |
| `rustle.bob_hz` | `src/params.rs` | (1.6, 2.5) | Slowest and fastest swing of a tree about its lean, rad/s |

## Tests

- `cargo test`: the SDF is negative on the lake and changes sign at both shores; the build is identical every time; `tree_count` trees are placed, none on the lake, across the beam or in front of the staff; rays from the lens up to 5° above and below the vane are all stopped by the ground.
- `src/sim/rustle.rs`: a click picks the crowns near it and none on the open lake; a shake dies away, and restarting never adds up; flecks start on their tree; layouts match the WGSL.
- `src/scene/trees.rs`: every tree's segments and occluder vertices can be told apart in the shaders.
- By hand, rustle, headless (desktop, Apple M3): a click on a clump shivers it and drops snow, lines and cones together; 1200 frames at 1920 × 1080 take about 4.5 ms each.
- By hand, rustle, web (headless Chrome over CDP, 1280 × 657, frame cap off): the same; about 825 fps idle and 795 with 20 clicks in 5 s, worst frame 19 ms, no errors. Not checked: the desktop window.
- By hand, headless (desktop, Apple M3), with the defaults: composition and hidden lines at 1920 × 1080, 1280 × 800 @2×, 2560 × 1080 and 390 × 844 @3×; no moiré seen. About 3 ms a frame or less up to 2560 × 1600.
- By hand, web (headless Chrome over CDP, 1280 × 657 @2×): the same frame as the desktop. Headless Chrome on this machine caps even a blank page at 30 fps; with the frame limit off the scene ran at over 1000 fps.
- The owner approved the composition (2026-12-14). 60 fps in the desktop window and in a real browser has not been measured.

## Changes

- 2026-12-13: Doc created from the initial plan; nothing built yet.
- 2026-12-13: The target is now a levelling staff with a red-and-white hatched aim mark, replacing the bullseye board; lake width and instrument scale are tunable ([decisions](../decisions.md): Q3, Q4, Q20).
- 2026-12-13: The staff is enlarged like the instrument and the vane further, to at least about 12 px at 1080p; both scales are tunable ([decisions](../decisions.md): Q22).
- 2026-12-13: The far shore becomes a deep treeline on a rising wooded slope, backstopping upward misses, and the vane moves up to mid-canopy height ([decisions](../decisions.md): Q24).
- 2026-12-14: M2 built: lake SDF and ice grid, shoreline, snow drifts and wooded slope, conifers, staff and vane. Line widths thin in small views ([line-renderer](line-renderer.md)). Frame time headless (Apple M3): about 2–3 ms at 1920 × 1080 and 2560 × 1600.
- 2026-12-14: M4: the ice grid is cut into short pieces and the surface is tessellated, both for the moving ice.
- 2026-12-14: M2 done: the owner approved the composition and the todo is closed. The ridge and crack lines were left to the ice feature (M4), so the composition was locked without them.

- 2026-12-14: The trees sway with the wind, and a click near them off the ice rustles a clump and drops snow (`scenery-tree-rustle` todo).

- 2026-12-14: The shake is five times slower (`rustle.shake_hz` 6 → 1.2), at the owner's request.

- 2026-12-14: Tree rustle done: the owner said it looks good, and the `scenery-tree-rustle` todo is closed.

- 2026-12-14: Values set by eye or ear that were written into the code became tunables, with the same defaults.

## Gotchas

- `TREE_VERTICES` is written out in `sway.wgsl` too; a test compares them.
- The tree occluder shader finds its tree from the vertex number, so `Scene::tree_occluders` must hold the trees' cones only, in order.
- The beam's ray cast ignores the sway. It lands mostly low on a tree, where the offset is about a pixel.
- **Moiré:** a regular grid under isometric projection produces interference patterns. The line shader's anti-aliasing should handle it; if not, rotate the grid slightly or jitter its density.
- **Aim-mark hatching** is dense and small at far-shore scale, so it can alias or turn to mush under bloom. Tune the hatch spacing by eye against the line width.
- The ground occluder hides anything that dips under it. A line near the shore must lie on the surface (`Ground::height`), not at y = 0.
- The camera fits a box, so black corners around the diagonal scene are expected.

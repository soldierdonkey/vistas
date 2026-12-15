# line-renderer

Draws every line in the scene as an instanced, screen-space quad with a glowing core, after a black occluder pre-pass that hides lines behind solid objects. This is the core of the look. Built in M1; it draws the [scenery](scenery.md) since M2.

## Files

- `src/gpu/lines.rs`: `LineRenderer` (both pipelines and their pass), `Segment`, `Material`, `OccluderMesh`
- `shaders/lines.wgsl`: quad expansion, the core and halo, depth, and the impact light
- `shaders/occluder.wgsl`: black, depth-only pre-pass with a small depth bias
- `shaders/lake.wgsl`: `lake_sample`, the bilinear read of a lake texture, shared with the [wind](wind.md)'s particles and the [instrument](instrument.md)'s readback
- `shaders/segment.wgsl`: `Segment`, for the compute shaders that write lines

## How it works

Passes 1 and 2 of the [frame pipeline](../architecture.md#frame-pipeline), in one render pass (`LineRenderer::draw`), which clears the HDR colour target to black and the depth target to 1.

wgpu's built-in line primitive is always 1 px wide and has no anti-aliasing, so it can't be used.

- **Segments.** A `Segment` is one instance (40 bytes): endpoints `a` and `b`, a `material` id, `flags`, and `intensity` and `width`, which multiply the material's. Most segments leave both at 1, and a palette edit then changes every line of a material at once, with no geometry rebuilt. Trails can fade with `intensity` and the beam can taper with `width`. A zero-length segment (`Segment::dot`) is a round dot as wide as the material. `LineRenderer` draws three instance buffers: fixed segments, from the `Scene` given to `new` or `set_scene`; the particle trails and the [scenery](scenery.md#motion)'s snow flecks, buffers of the same `Segment`s written by compute passes ([wind](wind.md)) and passed to `draw`; and dynamic ones, rewritten each frame with `set_dynamic` (the cursor ring, cracks, instrument and beam).
- **Segment flags.** `OVERLAY` draws over everything (below). `JOINT` marks a piece of a polyline: it is cut square at both ends, because round caps overlap at the joints and additive blending turns them into beads.
- **Screen-space segments.** With the `SCREEN` flag, `a` and `b` are x, y in logical pixels from the top-left. They are drawn at the near plane over everything, take no impact light, and are never dimmed. The [entry-screen](entry-screen.md)'s text uses them, in the `text` material, which small views don't thin.
- **Scene brightness.** Every other fragment is multiplied by a brightness from the uniform: 1, except behind the entry screen.
- **Materials.** `Material` is an enum of line categories. Each one is a slot in a uniform array (`MAX_MATERIALS` = 24), filled every frame from `Palette::lines` in `LineRenderer::update`: colour × intensity in rgb, core width in logical pixels in a, and flags. The flags are fixed per material (`material_flags`): `ICE_DISPLACE` raises both endpoints by the drawn ice height plus `ice.line_lift` (ice, shoreline, ridge, crack; the texture is from [ice](ice.md)), and `SHORE_FADE` fades fragments out at the shoreline using the lake SDF (ice). Both textures are `R32Float` over the rectangle `lake_map`, sampled bilinearly by hand. `NO_HALO` (particle, fleck) skips the line's own halo, which keeps the quads of hundreds of thousands of trail segments narrow; bloom still glows them. 
- **Small views.** Widths are in pixels, so when the whole scene is small the halos would fill the grids into a haze. Below `full_width_zoom` logical pixels per metre, `Renderer` passes a `fit` factor (down to 0.3) that thins every line and halo in proportion. The cursor ring keeps its size.
- **Constant width.** The vertex shader projects both endpoints to physical pixels, then builds a quad around the segment in screen space: along it from `a` to `b` plus round ends, and across it on both sides. Its reach is the core's half-width, plus half a pixel, plus 2.5 halo radii. Widths are in logical pixels × the scale factor, so a line is equally wide at any viewport size and on high-DPI screens.
- **Core and halo.** The fragment shader takes the distance `d` from the segment (a capsule, so ends and dots are round). The core is `clamp(half_width + 0.5 − d, 0, 1)`: full inside, with a 1-pixel ramp at the edge, which is the anti-aliasing. The halo is `glow.strength · exp(−(distance past the core ÷ glow.radius)²)`, and the fragment takes whichever of the two is larger. A line narrower than one pixel is drawn one pixel wide and dimmed by its width, so its brightness per unit length holds and thin dense lines don't shimmer.
- **Depth.** The quad's depth follows the segment, extended linearly over the round ends, and is clamped to 0–1. With the `OVERLAY` flag it is pinned to 0 instead, so the segment draws over everything, even outside the depth range fitted to the scene (the cursor ring).
- **Blending.** Additive (`One + One`) into the `Rgba16Float` HDR target, with depth test `LessEqual` and no depth write.
- **Occluders (pass 1).** Solid geometry (`OccluderMesh`: positions and triangle indices, no culling) is drawn first in black, writing depth. Lines behind it then fail the depth test ([decisions](../decisions.md): Q12). The occluder shader pushes each vertex back by `OCCLUDER_DEPTH_BIAS` (1e-4 in NDC depth, a few hundredths of a world unit) so that lines lying on a surface win: the ice grid and snow lines on the ground. The bias is not a look setting, so it is a constant in `lines.rs`, passed in through the uniform.
- **The moving surface.** `Scene::surface`, under snow and ice alike, is a second occluder mesh, drawn by `vs_surface`, which raises each vertex by the ice height (zero off the lake). The staff stands still. The trees' cones are a third mesh, drawn by `vs_tree`, which moves them with `moved_with_tree` ([scenery](scenery.md#motion)), as `vs_main` in `lines.wgsl` moves their segments. The tripod and level move: their occluders are rewritten each frame with `set_moving`.
- **Impact light.** The uniform carries the [beam](beam.md)'s landing point, `impact.intensity`, `impact.colour` and `impact.radius`. Every line fragment adds `colour · intensity · exp(−(distance ÷ radius)²)` to its own colour, using its world position along the segment, so trees, snow, ice, trails and the staff near the landing point light up. `OVERLAY` lines (the cursor ring) don't.

## Config / tunables

All in `Palette` (`src/params.rs`, [tunables](tunables.md)). The scene's materials are listed in [scenery](scenery.md#config--tunables) and [instrument](instrument.md#config--tunables). A `LineMaterial` has `colour` (linear RGB), `intensity` (multiplies the colour into HDR) and `width` (the core's width in logical pixels).

| Key | File | Default | Effect |
| --- | --- | --- | --- |
| `lines.cursor`, `lines.particle` | `src/params.rs` | see [wind](wind.md#config--tunables) | The cursor ring and the trails |
| `full_width_zoom` | `src/params.rs` | 9.0 | Logical px per metre below which lines thin |
| `glow.radius` | `src/params.rs` | 1.5 | Gaussian radius of each line's halo beyond the core, in logical pixels |
| `glow.strength` | `src/params.rs` | 0.15 | Brightness of the halo next to the core, relative to the core |

## Tests

- `src/gpu/lines.rs` unit tests (`cargo test`): `Segment`'s layout matches the vertex attributes; the uniform's size matches the WGSL; `OccluderMesh::add_box` is closed (every edge shared by two triangles).
- `src/platform/headless.rs` GPU tests: the cursor ring (with `OVERLAY`) surrounds the cursor at scale 1 and 2, and shows over ground outside the scene bounds.
- By hand, headless (desktop, Apple M3), with the defaults: the block hides the grid behind it; all its visible edges draw in full, including the three inner ones that meet at its near corner; the Y axis's core is 4 logical px wide at scale 1, at scale 2 and in a 900 × 500 viewport; no moiré on the grid at 1280 × 800, 640 × 400 or 500 × 900 @2×.
- By hand, web (headless Chrome over CDP, `--enable-unsafe-webgpu`, DPR 2): the same frame as the desktop's headless run, at 60 fps.
- By hand, debug desktop window: editing `tunables.ron` changes the frame live (checked by the owner).

## Changes

- 2026-12-13: Doc created from the initial plan; nothing built yet.
- 2026-12-14: M1: instanced screen-space lines with a core and halo, the occluder pre-pass with a depth bias, and the test scene; `Palette` materials. Frame time with bloom and the composite (headless, Apple M3, no vsync): about 2.9 ms at 2560 × 1600, 1.1 ms at 1280 × 800. Chrome: 60 fps at 2560 × 1314.
- 2026-12-14: M1 done: live `tunables.ron` edits in the debug desktop window checked by the owner; the M1 todo is closed. Its notes (segment multipliers, the tonemap choice, glow tuning, the RON merge) are in git history and in this doc, [post-processing](post-processing.md) and [tunables](tunables.md).
- 2026-12-14: M2: materials for the scenery, per-material ice displacement and shoreline fade, `set_scene`, thinner lines in small views; the test scene is gone. Frame time headless (Apple M3): about 2–3 ms up to 2560 × 1600.
- 2026-12-14: M4: the ridge and crack materials, the line lift, and the surface occluder that moves with the ice.
- 2026-12-14: M3: the particle trail buffer, the `JOINT` segment flag and the `NO_HALO` material flag; the cursor dot became a ring.

- 2026-12-14: M6: screen-space segments, the `text` material and the scene brightness.
- 2026-12-14: M5: the impact light, the moving occluders, the beam, halo and spark materials, and 24 material slots.

- 2026-12-14: `lake_sample` and the WGSL `Segment` now have one definition each, joined to the shaders that use them with `concat!`. The headless renders are byte-identical.

## Gotchas

- Moiré on dense grids: see [scenery](scenery.md#gotchas). When the whole scene is only a few hundred logical pixels across, grid cells are a few pixels wide and full-width halos fill them into a lit haze. That comes from density, not aliasing; `full_width_zoom` handles it.
- A segment's depth must follow the segment itself. Interpolating it from one end of the quad to the other (round ends included) shifts it back near the near end, and faces then cut wedges out of the halo.
- Halos are depth-tested like the core. Where a line runs along a face's far edge, the half of its halo over the face is hidden. Bloom, which runs after, spreads both ways.
- Round ends overlap at polyline joints, and with additive blending the joints glow brighter. That doesn't matter for the grid; the trails and the cursor ring use `JOINT`.

# wind

The single wind field, the particles that show it as trails, and cursor stirring. Built in M3. The [ice](ice.md) is forced by the same field, so what the trails show is what the ice feels.

## Files

- `shaders/common.wgsl`: noise, curl noise, and the wind field, `wind(pos, t)`
- `shaders/particles.wgsl`: the compute pass that advects the particles and writes their trails as line segments
- `src/sim/mod.rs`: the `sim` module tree
- `src/sim/wind.rs`: `WindUniforms`, `ImpulseRing`, `WindBinding` (uniforms and ground map), `random_seed`, and the GPU tests of the field
- `src/sim/particles.rs`: `Particles`, their buffers and compute dispatch
- `src/input.rs`: `Pointer` (cursor or finger) and `Stirrer` (movement → impulses)
- `src/gpu/renderer.rs`: steps the simulation, draws the cursor ring
- `src/gpu/lines.rs`, `shaders/lines.wgsl`: draws the trail buffer ([line-renderer](line-renderer.md))
- `src/scene/mod.rs`: `GroundMap`, the terrain and forest the wind reads
- `src/platform/web.rs`, `src/platform/mod.rs`: `?seed=`
- `tests/shaders.rs`: naga validation of every shader

## How it works

### The wind field (single source of truth)

`wind(pos, t)` in `common.wgsl` returns a velocity in m/s. WGSL has no includes, so each shader that needs it is concatenated after `common.wgsl`, and binds `WindBinding` (`WindUniforms` and the ground map) at group 0. It exists only in WGSL, and is tested on the GPU.

- **Autonomous wind** (`wind_autonomous`): a base flow along `Wind::direction` (world +X + Z, left to right on screen; [decisions](../decisions.md): Q23), plus two octaves of curl noise carried along with it, all scaled by a gust envelope. The envelope is noise that travels downwind at `gust_speed`, so gust fronts visibly cross the lake.
- **Forest.** Below the treetops the wind loses up to `canopy_drag` of its speed, in proportion to how wooded the spot is, and gains small curl-noise eddies. Full drag up to 60% of the treetops' height, none above them. So trails among the trees are short and faint.
- **Terrain.** The wind rises and falls with the slope under it (`terrain_rise`), so near the ground it follows the hillside and the drifts. The effect dies off over `terrain_reach` of height.
- **Stir** (`wind_stir`): the sum of the impulses, each a Gaussian that spreads and decays, fading with height above the ground and following the slope. It never opposes the autonomous wind: the opposing part is turned into curl-noise eddies across it. Then it is capped at `Stir::cap` of the local autonomous speed. So stirring only adds energy ([decisions](../decisions.md): Q11).

### Particles

One compute dispatch (`advect`) per frame does everything, with no CPU readback:

1. Move each particle by `wind() × dt`. Skimming particles (`skim_share`) stick to the ground from `GroundMap`, hopping as blowing snow (less over ice).
2. Respawn. A particle that left the ground rectangle re-enters on an upwind edge, chosen in proportion to the air flowing in through it. One whose lifetime ended reappears anywhere: sending those upwind too would thin out the downwind half.
3. Record its trail: a ring of `trail_length` points, one every `trail_interval`, the newest following the particle. A respawn collapses the whole ring, so nothing streaks across the scene.
4. Write the trail as `trail_length − 1` line-renderer `Segment`s with the `JOINT` flag, faded along the trail, with age, and near the ground's edges, and brighter in faster air.

`GroundMap` is a 1 m grid of surface height (from `Ground::height`, so the same drifts as the snow mesh), shore distance (the lake mask), treetop height and how wooded the spot is (from the planted trees, spread 1.5 m past their branches). `WindBinding` uploads it, so everything that calls `wind()` reads it. Skimming particles also add the moving [ice](ice.md)'s drawn height, from its own texture.

### Cursor control (stirring)

Settled in [decisions](../decisions.md): Q9–Q11.

- `Pointer` follows the mouse, or the first finger to touch. A finger landing or lifting resets the path, so a jump isn't read as movement. Its clicks and short taps don't stir; they crack the ice ([ice](ice.md#cracks)).
- `Renderer` casts its ray onto the terrain (`Camera::unproject_to_surface` with `GroundMap::height`), so over the slope it lands where the pointer appears to be. Past the border the surface carries on at the edge's height, so the ring doesn't break there. `Stirrer` smooths its velocity and drops one impulse every `spacing` metres travelled, pushing along the movement with a strength proportional to speed, up to `full_speed`. A still pointer emits nothing.
- The impulses are a ring of 32 slots in the wind uniforms; the oldest is recycled.
- A faint ring draped over the ground, of radius `Stir::radius`, marks the cursor. It draws over everything (`OVERLAY`), goes when the cursor leaves the window, and the system cursor stays visible (Q10).

### Seed

`Params::seed`, or `?seed=` in the web page's URL (which wins), or else a new one every run. It is logged at startup as `wind seed: N`. The headless run uses 1 unless `--tunables` sets one. The seed fixes the field; the particles also depend on frame timing, so a windowed run repeats closely, not to the pixel.

## Config / tunables

All in `src/params.rs` ([tunables](tunables.md)). A change to `particles.count`, `particles.trail_length`, `seed` or `layout` reallocates the particle buffers; everything else applies on the next frame.

| Key | File | Default | Effect |
| --- | --- | --- | --- |
| `seed` | `src/params.rs` | `None` | Fixes the wind's randomness |
| `wind.direction` | `src/params.rs` | `[1, 1]` | Base flow along world (X, Z) |
| `wind.speed` | `src/params.rs` | 6.0 | Base flow (m/s) |
| `wind.turbulence` | `src/params.rs` | 0.35 | Curl noise, relative to the base speed |
| `wind.turbulence_size` | `src/params.rs` | 11.0 | Eddy size (m) |
| `wind.turbulence_change` | `src/params.rs` | 0.15 | How fast eddies change (eddies/s) |
| `wind.turbulence_vertical` | `src/params.rs` | 0.3 | Vertical share of the turbulence |
| `wind.gust_strength` | `src/params.rs` | 0.9 | How much gusts add; 0 is steady |
| `wind.gust_size` | `src/params.rs` | 22.0 | Gust length along the wind (m) |
| `wind.gust_speed` | `src/params.rs` | 15.0 | Speed of the gust fronts (m/s); keep it above the fastest air (see Gotchas) |
| `wind.terrain_reach` | `src/params.rs` | 30.0 | Height over which the flow stops following the terrain (m) |
| `wind.canopy_drag` | `src/params.rs` | 0.75 | Share of the speed the forest takes away |
| `wind.canopy_eddies` | `src/params.rs` | 0.25 | Eddies among the trees, relative to the base speed |
| `wind.canopy_eddy_size` | `src/params.rs` | 3.0 | Their size (m) |
| `stir.cap` | `src/params.rs` | 0.9 | Most stirring adds, as a share of the local wind |
| `stir.radius` | `src/params.rs` | 5.0 | Impulse and cursor ring radius (m) |
| `stir.spread` | `src/params.rs` | 0.4 | Impulse growth (radii/s) |
| `stir.decay` | `src/params.rs` | 1.5 | Impulse fade time (s) |
| `stir.height` | `src/params.rs` | 7.0 | Height over which stirring fades (m) |
| `stir.strength` | `src/params.rs` | 8.0 | Speed one impulse adds at full cursor speed (m/s) |
| `stir.full_speed` | `src/params.rs` | 20.0 | Cursor speed over the ground for full strength (m/s) |
| `stir.spacing` | `src/params.rs` | 2.0 | Cursor travel between impulses (m) |
| `stir.smoothing` | `src/params.rs` | 0.08 | Velocity smoothing time (s) |
| `stir.scatter` | `src/params.rs` | 0.8 | Share of an opposing push turned into eddies |
| `particles.count` | `src/params.rs` | 3500 | Particles, at most 32768; the same on both outputs |
| `particles.trail_length` | `src/params.rs` | 20 | Points per trail, 2–64 |
| `particles.trail_interval` | `src/params.rs` | 0.065 | Time between trail points (s) |
| `particles.lifetime` | `src/params.rs` | 7.0 | Mean lifetime (s) |
| `particles.fade` | `src/params.rs` | 1.0 | Fade in and out (s) |
| `particles.edge_fade` | `src/params.rs` | 5.0 | Fade near the ground's edges (m) |
| `particles.height` | `src/params.rs` | 8.0 | Highest spawn height (m); spawns are thicker near the ground |
| `particles.skim_share` | `src/params.rs` | 0.12 | Share skimming as blowing snow |
| `particles.skim_height` | `src/params.rs` | 0.15 | Skimming height (m) |
| `particles.skim_hop` | `src/params.rs` | 0.6 | Hop height over snow (m); a third over ice |
| `lines.particle` | `src/params.rs` | colour `[0.72, 0.84, 1.0]`, intensity 0.18, width 1.0 | The trails |
| `lines.cursor` | `src/params.rs` | colour `[1.0, 0.73, 0.40]`, intensity 0.35, width 1.2 | The cursor ring |
| `trail.fade` | `src/params.rs` | 1.3 | Exponent of the head-to-tail fade (`Palette`) |
| `trail.gust_glow` | `src/params.rs` | 1.1 | How much faster air brightens a trail (`Palette`) |
| `particles.ice_hop` | `src/params.rs` | 1/3 | Share of `skim_hop` that particles hop on the ice |

## Tests

- `src/sim/wind.rs`: impulse slot recycling; the uniform layout; on the GPU, stirring against, with and across the wind stays within the cap and never lowers the local speed; the autonomous wind blows downwind and follows the seed; it follows a slope and slows in the trees. GPU tests skip without an adapter.
- `src/input.rs`: speed → strength; one impulse per spacing; none when still or after a jump; finger handling.
- `src/sim/particles.rs`: layouts and size clamps. `tests/shaders.rs`: every shader passes naga.
- By hand, headless (desktop, Apple M3): flow left to right with gusts; a crosswind `--drag` bends the trails along its path; near trees hide the trails behind them.
- By hand, web (headless Chrome over CDP, DPR 2): trails, `?seed=7` in the log, the ring under an emulated mouse and an emulated touch drag.
- By hand, live (the owner): the desktop window and a real browser both look right and hold about 60 fps.

## Changes

- 2026-12-13: Doc created from the initial plan; nothing built yet.
- 2026-12-13: Base flow set to world +X; stirring can only add energy ([decisions](../decisions.md): Q11, Q13).
- 2026-12-13: Base flow turned to the diagonal world +X + Z, so swells tip the tripod front to back ([decisions](../decisions.md): Q23).
- 2026-12-14: M3 built: the field, 3500 particles with trails (the same count on both outputs), stirring, the cursor ring and the seed. Frame time headless (desktop, Apple M3, no vsync): about 1.6 ms at 1280 × 800, 2.0 ms at 2560 × 1600. Web: headless Chrome ran at 30 fps, as did a blank page; with `--disable-frame-rate-limit --disable-gpu-vsync` the app's animation frames ran at about 560 per second. 60 fps in a window and in a real browser is not yet confirmed.
- 2026-12-14: The wind follows the terrain and slows in the forest. Before, trails from the top of the slope sailed out above it, and ran through the trees at full speed. Frame time unchanged (2.0 ms headless at 2560 × 1600).
- 2026-12-14: The cursor hits the terrain, and stirring is stronger: cap 0.9, strength 8, full speed 20 m/s.
- 2026-12-14: M3 done: checked live by the owner on both outputs, at about 60 fps with 3500 particles on each; the M3 todo is closed. Its notes (cut-square trail joints, respawn by cause) are in this doc and git history.

- 2026-12-14: Values set by eye or ear that were written into the code became tunables, with the same defaults.
- 2026-12-14: M8: the 4000 particles cost about 1.2 ms a frame (desktop, headless at 2940×1800). Over a simulated hour the wind at the tripod averaged 6.8–7.4 m/s in every five minutes, with no drift, and no NaN in the trails.

## Gotchas

- Gust fronts must outrun the air. At 9 m/s, with gusting air near 10 m/s, particles rode a front and piled up into a bright wall with a hard edge.
- Particle count may need to scale down on weaker GPUs ([roadmap risks](../roadmap.md#risks)).

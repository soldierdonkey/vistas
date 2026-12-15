# ice

The ice motion: a heightfield simulated on the GPU, forced by the wind, that moves the ice grid, with static pressure ridges, and cracks that the viewer clicks into the ice or that come on their own, rarely. Built in M4; the cracks were redone after M7.

## Files

- `src/sim/ice.rs`: `Ice` (the GPU passes), `substeps`, `Features` (the ridges), `Kick`, and their tests
- `src/sim/cracks.rs`: `Cracks` (clicked and natural cracks, chains, the running tips, refreezing), `Sound`, `Running`, and their tests
- `shaders/ice.wgsl`: `force`, `step`, `kick` and `publish`
- `src/gpu/renderer.rs`: runs the simulation, passes clicks to the cracks, the kicks to the ice and the sounds and growing arms to the audio, and draws the cracks
- `src/input.rs`: `Pointer::take_clicks`, the mouse presses and taps that crack the ice
- `src/app.rs`: takes the clicks for each frame, and the strikes and tips for the [audio](audio.md)
- `src/platform/headless.rs`: `--click`, to crack the ice in a headless run
- `src/scene/lake.rs`: `Sdf`, cloned into `Cracks` to keep cracks on the ice
- `src/gpu/lines.rs`, `shaders/lines.wgsl`, `shaders/occluder.wgsl`: the ice height moves lines and the surface ([line-renderer](line-renderer.md))
- `src/sim/particles.rs`, `shaders/particles.wgsl`: skimming particles ride the moving ice
- `src/scene/mod.rs`: `Scene::surface`
- `src/scene/lake.rs`: the ice grid, cut into short pieces
- `src/scene/shore.rs`: the surface under snow and ice, tessellated so it can bend
- `tests/shaders.rs`: naga validation

## How it works

### The heightfield

A damped wave equation on `ice.resolution`² cells over the rectangle of the lake's SDF. Cells off the lake are held at zero, so the shore pins the ice. A state texel is (height, vertical speed), ping-ponged between two `Rgba32Float` textures. Each frame, in one compute pass:

1. **`force`** evaluates `wind()` ([wind](wind.md)) on the ice on a grid half as fine each way, and turns the speed squared minus its running mean (`mean_time`) into pressure. A steady wind therefore doesn't hold the ice down. Stirring is part of `wind()`. The pressure is computed once per frame, not per timestep, because `wind()` is costly.
2. **`kick`**, only in a frame with kicks: a ring of downward speed (so the ice dips first) around each of up to `MAX_KICKS` (4) points, summed.
3. **`step`**, once per fixed timestep (`step`, at most 8 a frame; `substeps` keeps the remainder): semi-implicit Euler with implicit damping. The wave speed, viscosity and stiffness are lowered if the timestep can't carry them, and the height is clamped.
4. **`publish`** writes the drawn height (height × `exaggeration`, within ±`max_height`) to an `R32Float` texture.

Everything else samples that one texture, bilinearly by hand: the ice grid, shoreline, ridges and cracks (lines with `ICE_DISPLACE`, drawn `line_lift` above it), the surface occluder (`vs_surface`), the skimming particles, and the [readback](instrument.md#readback) under the tripod's feet. The [instrument](instrument.md#from-ice-to-tilt) tilts and rides with that readback.

A change of `ice.resolution` or `layout` starts the ice again, flat.

### Ridges

[Decisions](../decisions.md): Q6.

`Features::generate` walks `ridge_count` ridges as wandering polylines, with the scenery's fixed seed, so they're the same every launch. They keep 4 m to each side of the beam's path (x = 0), 7 m from the tripod and 2.5 m inside the shore (`clear`). A ridge is its foot line plus a zigzag crest of broken slabs. Ridges are part of the fixed segments.

### Cracks

[Decisions](../decisions.md): Q6. The plan and its decisions were in the `ice-click-cracks` todo, now completed (git history).

A run starts with no cracks. `Cracks` holds them, from the run's seed:

- **Clicks.** `Pointer` reports a left mouse press, or a touch that lifts within `stir.tap_time` having moved under `stir.tap_slop` logical pixels; a longer or wider touch only stirs. The renderer unprojects each click onto the ground and offers it to `Cracks::click`, which cracks the ice there and returns `true`, or returns `false` off the ice, leaving the click for anything else that might use it. The entry screen's click never gets here.
- **Natural cracks.** `Cracks::update` breaks one every `crack_interval` (none before its low end), at a random spot that is `clear` of the beam's path, the tripod and the shore. Clicked cracks go anywhere on the ice.
- **Groans.** `audio.groan_lead` before a natural crack breaks, `Cracks` decides it whole (`decide`: chaining, path and burst), reports `Sound::Groan` at its start, and holds it hidden until the break (`show`), even if a click has changed the ice by then. A chain that has since filled or begun to refreeze gets the arm as a new chain. If no arm can be made, the groan holds (`breaks: false`) and nothing follows. More groans that hold come on their own schedule, so that they are `audio.groan_hold` of all groans.
- **Chaining.** A crack started within `chain_radius` of a crack's drawn part branches from the nearest point on it: a new arm leaves at 35–75° to the crack, toward the side the click was on. Otherwise it is a new chain. An arm is a wandering path (`walk`, `ARM_STEP` pieces) of `arm_length`; of `HEADING_TRIES` headings, the one that runs furthest wins. Clicked arms stop 2.5 m inside the shore (less if the click was nearer); natural ones stay `clear`.
- **The running tip.** An arm is drawn from its start to its tip (`Arm::tip`). The tip runs at `crack_speed` in bursts of `crack_burst` metres, with pauses of `crack_pause` between them (`plan_run`). The last `TIP_LENGTH` behind a running tip is `crack_tip` times brighter.
- **The burst.** Each new arm also bursts outward from its first point (`burst`): `star_legs` jagged legs of `star_length`, spaced unevenly round the circle with the arm as one of them, thinning toward their ends; a leg forks with chance `star_fork`, and a bent arc joins two neighbouring legs with chance `star_ring`. It spreads from the centre at `star_speed`, at `crack_star` of the arm's brightness. It keeps to the same ground as its arm, counts for chaining (a click near it branches from it), refreezes with its chain, and doesn't count toward `max_arms`. It adds no kicks of its own. A click that adds no arm (a full chain) adds no burst, and reports `Sound::Snap`.
- **Kicks.** A crack's start kicks the heightfield with `crack_strength` over `crack_radius`; each time a tip sets off after a pause, it kicks at the tip with `tip_kick` of that over 0.6 of the radius. Each kick flashes its arm (`crack_flash`, fading over `flash_time`). The [audio](audio.md) follows the growing arms themselves (`Cracks::running`), not the kicks. Kicks queue in `Cracks` and the ice takes up to `MAX_KICKS` a frame.
- **Refreezing.** A chain is an arm and every arm branched from it. It fades out as one over `refreeze_fade`, once nothing has been added to it for `heal_time`; adding an arm resets that clock. Past `max_arms` live arms the oldest other chains refreeze early, and past twice that they go at once. A chain holding `max_arms` arms still kicks and resets its clock when clicked, but grows no more.
- **Effect on the ice.** Kicks only. The lines don't change `step`; a "soft seam" (a crack mask lowering `stiffness`) is an idea for later.

A change of `ice.resolution` or `layout` clears the cracks with the ice; a change of seed keeps them (`Cracks::reseed`).

## Config / tunables

| Key | File | Default | Effect |
| --- | --- | --- | --- |
| `ice.resolution` | `src/params.rs` | 256 | Cells each way, 32–512; the same on both outputs |
| `ice.step` | `src/params.rs` | 1/120 | Fixed timestep (s) |
| `ice.wave_speed` | `src/params.rs` | 7.0 | Wave speed (m/s) |
| `ice.damping` | `src/params.rs` | 0.45 | Damping (1/s) |
| `ice.viscosity` | `src/params.rs` | 0.08 | Damping of short ripples (m²/s) |
| `ice.stiffness` | `src/params.rs` | 0.6 | Pull back toward flat (1/s²) |
| `ice.pressure` | `src/params.rs` | 0.0012 | Downward acceleration per (m/s)² of wind above the mean |
| `ice.mean_time` | `src/params.rs` | 8.0 | How slowly that mean follows (s) |
| `ice.exaggeration` | `src/params.rs` | 12.0 | Drawn height per simulated height |
| `ice.max_height` | `src/params.rs` | 1.5 | Largest drawn height (m) |
| `ice.line_lift` | `src/params.rs` | 0.08 | How far above the ice its lines are drawn (m) |
| `ice.crack_interval` | `src/params.rs` | `[60, 180]` | Time between natural cracks (s); none before the low end |
| `ice.crack_strength` | `src/params.rs` | 0.5 | Speed a crack's start gives the ice (m/s, before exaggeration) |
| `ice.crack_radius` | `src/params.rs` | 2.0 | Radius of the ring it starts (m) |
| `ice.tip_kick` | `src/params.rs` | 0.4 | A tip's kick after a pause, as a share of `crack_strength` (its ring is 0.6 of `crack_radius`) |
| `ice.flash_time` | `src/params.rs` | 0.9 | Fade of a kick's flash (s) |
| `ice.star_legs` | `src/params.rs` | `[4, 7]` | Legs of the burst around a crack's start (at most 16) |
| `ice.star_length` | `src/params.rs` | `[0.8, 3.0]` | Length of a leg (m) |
| `ice.star_fork` | `src/params.rs` | 0.4 | Chance a leg forks |
| `ice.star_ring` | `src/params.rs` | 0.45 | Chance of an arc between neighbouring legs |
| `ice.star_speed` | `src/params.rs` | 9.0 | How fast the burst spreads (m/s) |
| `ice.chain_radius` | `src/params.rs` | 2.0 | A crack started this close to another branches from it (m) |
| `ice.arm_length` | `src/params.rs` | `[5, 10]` | Length of one arm (m) |
| `ice.crack_speed` | `src/params.rs` | 20.0 | Speed of a running tip (m/s) |
| `ice.crack_burst` | `src/params.rs` | `[1, 3]` | How far the tip runs between pauses (m) |
| `ice.crack_pause` | `src/params.rs` | `[0.1, 0.6]` | How long the tip pauses (s) |
| `ice.heal_time` | `src/params.rs` | 180.0 | Time a chain lasts after its last arm (s) |
| `ice.refreeze_fade` | `src/params.rs` | 8.0 | Time a chain takes to fade out (s) |
| `ice.max_arms` | `src/params.rs` | 40 | Arms before the oldest chain refreezes early; also the most one chain holds |
| `stir.tap_slop` | `src/params.rs` | 10.0 | Furthest a finger may move and still tap (logical px) |
| `stir.tap_time` | `src/params.rs` | 0.3 | Longest a finger may stay down and still tap (s) |
| `layout.ice_step` | `src/params.rs` | 0.8 | Longest straight piece of a grid line (m) |
| `layout.ridge_count` | `src/params.rs` | 4 | Pressure ridges |
| `lines.ridge` | `src/params.rs` | colour `[0.55, 0.80, 1.0]`, intensity 0.34, width 1.1 | The ridges |
| `lines.crack` | `src/params.rs` | colour `[0.70, 0.92, 1.0]`, intensity 0.36, width 1.0 | The cracks |
| `crack_flash` | `src/params.rs` | 6.0 | Brightening of an arm as it kicks (`Palette`) |
| `crack_tip` | `src/params.rs` | 3.0 | Brightening of a running tip (`Palette`) |
| `crack_star` | `src/params.rs` | 0.85 | Brightness of the burst, against its arm (`Palette`) |
| `ice.arm_step` | `src/params.rs` | 0.9 | Length of an arm's straight pieces, m |
| `ice.star_step` | `src/params.rs` | 0.45 | Length of the pieces of a burst's legs, m |
| `ice.tip_ring` | `src/params.rs` | 0.6 | A tip's kick ring, as a share of `crack_radius` |
| `ice.ring_width` | `src/params.rs` | 0.5 | Width of a kick's ring, as a share of its radius |
| `crack_tip_length` | `src/params.rs` | 0.6 | Bright piece behind a running tip, m (`Palette`) |

## Tests

- `src/sim/ice.rs`: the substep count; ridges are fixed and keep clear. `src/sim/cracks.rs`: no cracks at the start; natural cracks come within the interval, keep clear and follow the seed; a click off the ice does nothing; a click cracks there, and the tip only moves on, pauses, and kicks at the tip after each pause; a click near a crack branches from it toward the click's side, and one far off makes a new chain; a crack bursts all round its start, spreading over time, and a click on a leg's end branches from it; a chain refreezes unless added to, fading at half strength halfway; the cap refreezes the oldest first and bounds a spammed chain; a natural crack groans `groan_lead` before it breaks and shows the arm decided then; where no arm can grow the groan holds; `groan_hold` of groans hold and no crack follows them; a growing arm is reported until grown, and a click on a full chain snaps; the uniform's size.
- `src/input.rs`: a short, still tap clicks, and a drag, a hold or a cancelled touch doesn't; a left press clicks where the cursor is.
- `src/platform/headless.rs`: `--click` parsing.
- On the GPU (skipped without an adapter): an impulse on flat ice spreads and decays, and cells off the lake stay at zero; the strongest forcing and hand-edited values stay finite and bounded; the default wind moves the ice, within the limit.
- By hand, headless (desktop, Apple M3): swells bend the grid and hidden lines stay right; a crack flashes and its ring spreads. Stirring one spot of a test pond raised the motion within 4 m of it by about 30% (RMS 0.53 → 0.69 m).
- By hand, web (headless Chrome over CDP): the scene with the cursor stirring, and the frame rate and readback figures below.
- By hand, cracks, headless (desktop, `--click`, at 2×): no crack lines at the start; a click shows a bright dot, then a short bright piece, then a longer arm with a bright tip, settling at the base brightness by 2.5 s; a click beside its middle branches off toward the click; a click 4–5 m away makes a separate crack.
- By hand, cracks, web (headless Chrome 159 over CDP, 1280 × 800): the same after entering, with mouse clicks; an emulated touch tap cracks the ice and a touch drag doesn't; no console errors.

## Changes

- 2026-12-13: Doc created from the initial plan; nothing built yet.
- 2026-12-13: Ridges, cracks and crack events are settled, no longer a default ([decisions](../decisions.md): Q6).
- 2026-12-13: The ice feature owns the static ridge and crack lines, generated in `src/sim/ice.rs` and drawn in M4 ([scenery](scenery.md#changes)).
- 2026-12-14: M4 built, with a 256² heightfield on both outputs. Frame time headless (desktop, Apple M3, waiting for each frame): about 1.8 ms at 1280 × 800, 2.4 ms at 2560 × 1600. Web (headless Chrome, 1280 × 800): a steady 60.0 fps while stirring, worst frame 16.8 ms. The desktop window was not measured.
- 2026-12-14: M4 done: the owner closed the todo. Its notes are in this doc, [instrument](instrument.md#readback) and git history.
- 2026-12-14: Cracks redone (`ice-click-cracks` todo): no fixed crack lines, rare natural cracks (`crack_interval` `[60, 180]` s, was `[10, 30]`), clicks and taps crack the ice, cracks near others branch, tips run in stutters with a kick at each restart, chains refreeze, and the ice takes up to 4 kicks a frame. `layout.crack_count` is gone. Frame time headless (desktop, Apple M3, 1280 × 800, waiting for each frame): 1.81 ms with 20 cracks, 1.78 ms without. Web (headless Chrome, 1280 × 800, frame cap off): about 820 fps idle and with 12 cracks running, worst frame 19 ms in both, so well above 60 fps. The desktop window was not opened.
- 2026-12-14: Each crack now bursts radially from its start, at the owner's request. Headless (desktop, Apple M3, 1280 × 800) with 20 cracks: about 1.8 ms a frame, unchanged. Web (headless Chrome, frame cap off): about 820 fps with 12 cracks running, worst frame 19–20 ms in three runs (one earlier run had a single 35 ms frame). The desktop window was not opened.
- 2026-12-14: A kick now pushes the ice down first instead of up, at the owner's request.
- 2026-12-14: Natural cracks are decided `groan_lead` ahead for their [audio](audio.md) groan, with some groans that hold.
- 2026-12-14: `ice-click-cracks` todo completed: the owner confirmed that click cracks work, which closes the desktop check.

- 2026-12-14: The cracks moved from `ice.rs` to `cracks.rs`, with no change in behaviour.

- 2026-12-14: Values set by eye or ear that were written into the code became tunables, with the same defaults.
- 2026-12-14: M8: a heightfield of 128 or 512 cells makes no measurable difference to the frame time. Over a simulated hour: no NaN, the lake's mean height stayed within ±0.025 m with no trend, and the height stayed within its limit.

## Gotchas

- Lines and the surface under them are cut into pieces that don't line up, so a line dips slightly under a curved surface and gets hidden in places; `line_lift` keeps it above.

# beam

The laser: a straight ray from the instrument's objective lens, cast to where it first lands, moving freely (a never-hit circle around the aim mark is built but off), and drawn as a glowing line that lights up where it lands. Built in M5.

## Files

- `src/sim/beam.rs`: `aim` (soft cap and never-hit push), `Push`, `World` (the ray cast), `Sparks` (sparks and flare), `draw` (the two beam lines), and their tests
- `src/gpu/renderer.rs`: the frame order, readback → tripod → aim → cast → draw
- `src/scene/level.rs`: the telescope turns to the aim ([instrument](instrument.md))
- `src/scene/trees.rs`, `src/scene/target.rs`: the whorls and the staff's rod the ray meets
- `src/gpu/lines.rs`, `shaders/lines.wgsl`: the beam materials and the impact light ([line-renderer](line-renderer.md))
- `src/params.rs`: `Params::beam`, `Palette::impact`, `lines.beam`, `lines.beam_halo`, `lines.spark`

## How it works

The tilt it starts from comes from [instrument](instrument.md).

### Aiming

Each frame `aim` starts from the telescope's rest aim (at the vane's centre) carried by the tripod's pose, then:

1. **Soft cap.** The beam's rise above its rest elevation saturates as `up_limit · tanh(rise / up_limit)`, so it can't clear the treeline backstop into the sky ([decisions](../decisions.md): Q24). Downward it is untouched: no clamp (Q25).
2. **Never hit (off by default).** With `forbidden_factor` above 0, where the ray would cross the vane's plane within `forbidden_factor` vane radii of its centre, it is pushed out to that circle ([decisions](../decisions.md): never-hit zone, Q22). Only the mark is protected; the rest of the staff can be hit.

Both are applied to the drawn telescope, which turns about its pivot; the pivot, lens and landing point stay on one line.

**The push direction** has memory (`Push`), so the aim never jumps. It starts over the top of the mark, and turns toward the miss at up to `push_rate` × (miss ÷ radius)² radians per second, the square capped at 2. A miss crossing the centre therefore keeps being pushed the old way, then goes round. While the push is still behind the miss, the part of the miss beyond the circle counts only as far as the push points at it (cos² of the lag), so the way round follows the circle's edge instead of swinging out sideways.

**Amplification.** The lake is about 66 m from lens to vane, so 1° of pitch is 1.15 m at the far shore. Roll only sways the head, and the landing point moves sideways by just that ([decisions](../decisions.md): Miss direction).

### Landing

`World::cast` returns the nearest hit of:

- the snow and ice: a march over `GroundMap`'s heights (flat at 0 on the lake) and a bisection. The drawn swells are ignored;
- each tree: an upright cylinder for the trunk and a cone for each whorl;
- the staff's rod (a box) and the vane (a disc).

### Drawing

- Two lines from the lens to the landing point: a wide dim `beam_halo`, cut square at both ends, and a bright `beam` core.
- **Flare:** a dot and 11 short flickering rays facing the camera.
- **Sparks:** CPU particles thrown back off the landing point, falling under `spark_gravity`, drawn as short streaks.
- Flare and sparks are drawn 1.2 m toward the camera, so the surface they come from doesn't hide half of them.
- **Impact light:** every line near the landing point takes on the beam's colour ([line-renderer](line-renderer.md#how-it-works)).

## Config / tunables

| Key | File | Default | Effect |
| --- | --- | --- | --- |
| `beam.forbidden_factor` | `src/params.rs` | 0 | Forbidden radius in vane radii (1–2); 0 is off |
| `beam.up_limit` | `src/params.rs` | 3.5 | Soft cap: rise above the rest aim, degrees (kept within 1.6–4) |
| `beam.push_rate` | `src/params.rs` | 4.0 | How fast the push direction turns (rad/s for a miss on the circle) |
| `lines.beam` | `src/params.rs` | colour `[1.0, 0.16, 0.09]`, intensity 3.2, width 1.6 | Core and flare |
| `lines.beam_halo` | `src/params.rs` | colour `[1.0, 0.05, 0.03]`, intensity 0.16, width 7.0 | Halo line |
| `lines.spark` | `src/params.rs` | colour `[1.0, 0.55, 0.25]`, intensity 2.0, width 1.2 | Sparks |
| `impact.colour` | `src/params.rs` | `[1.0, 0.22, 0.10]` | Light cast on nearby lines (`Palette`) |
| `impact.intensity` | `src/params.rs` | 1.4 | Its strength |
| `impact.radius` | `src/params.rs` | 3.5 | Its falloff radius (m) |
| `impact.flare_size` | `src/params.rs` | 1.3 | Longest flare ray (m) |
| `impact.spark_rate` | `src/params.rs` | 30 | Sparks per second |
| `impact.spark_speed` | `src/params.rs` | 6.0 | Starting speed (m/s) |
| `impact.spark_life` | `src/params.rs` | 0.6 | Longest life (s) |
| `impact.spark_gravity` | `src/params.rs` | 9.0 | Fall (m/s²) |
| `impact.flare_rays` | `src/params.rs` | 11 | Rays in the flare |
| `impact.flare_core` | `src/params.rs` | 3.5 | Width of its centre, in beam widths |
| `impact.flare_width` | `src/params.rs` | 0.7 | Width of its rays, in beam widths |
| `impact.flare_intensity` | `src/params.rs` | 0.45 | Brightness of its rays, against the beam's |
| `impact.flare_flicker` | `src/params.rs` | 0.3 | Share by which the rays flicker |
| `impact.spark_streak` | `src/params.rs` | 0.05 | A spark's streak, as seconds of its flight |

## Tests

- `src/sim/beam.rs`: the ray against each shape; with no circle a level tripod hits the mark; with it, over 100,000 random tilts the aim never crosses the mark's plane inside the forbidden radius; a tilt wandering at the ice's pace never makes the aim jump; a miss crossing the centre keeps its push direction; a low beam lands on the snow or the ice; no tilt sends it over the slope, with or without trees; the soft cap is smooth.
- By hand, headless (desktop, Apple M3): the beam, flare and lit trees, staff and ice. A temporary log over 2 minutes (seed 1) with the defaults: the landing point was on the ice or near the lake about 5% of the time, and on the edge of the forbidden circle (on at the time) about half of it.
- By hand, web (headless Chrome over CDP): the same scene, idle and stirring.

## Changes

- 2026-12-13: Doc created from the initial plan; nothing built yet.
- 2026-12-13: The forbidden radius is centred on the staff's aim mark; the vertical clamp is dropped in favour of stronger vertical damping, so a low beam can land on the ice or snow ([decisions](../decisions.md): Q3, Q8).
- 2026-12-13: The forbidden radius is set as a factor of the vane's radius ([decisions](../decisions.md): Q22).
- 2026-12-13: Honest physics: the misses run up and down, not sideways. A treeline backstop and a soft upward cap replace the low-beam damping rule ([decisions](../decisions.md): Miss direction, Q24, Q25).

- 2026-12-14: M5 built: aim with the soft cap and never-hit push, the ray cast, the beam, flare, sparks and impact light. Frame time headless (desktop, Apple M3): about 2.5 ms at 2560 × 1600. Web (headless Chrome, 2560 × 1600): 60.0 fps idle and stirring, worst frame 16.8 ms. The desktop window was not measured.

- 2026-12-14: The forbidden circle is off by default, at the owner's request: the beam moves freely ([decisions](../decisions.md): Never hit). M5 closed; the owner was happy with the motion.

- 2026-12-14: Values set by eye or ear that were written into the code became tunables, with the same defaults.

## Gotchas

- With the circle on, the beam rests on it whenever the tripod is nearly level, so calm spells show a steady graze above or below the mark. With it off, they rest on the mark.

- Viewers have to connect the tiny tilt to the big miss. Levers if they don't: more `wobble_exaggeration` and a livelier spirit bubble. A ghost aim line was ruled out ([decisions](../decisions.md): Q5, Q14).

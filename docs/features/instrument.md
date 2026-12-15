# instrument

The tripod and the late-1800s wooden level on top of it, and how the wobbling ice tilts them. Geometry built in M2, the readback in M4, the tilt in M5.

## Files

- `src/scene/level.rs`: `Level`, the tripod and instrument geometry, its transform, feet, aim and lens
- `src/sim/tripod.rs`: `Tripod` and `Plane`, foot heights → damped tilt and pose
- `src/gpu/readback.rs`: `Readback` and `StagingRing`, the async readback of the three foot heights, plus the wind speed at the tripod for the [audio](audio.md)
- `shaders/readback.wgsl`: the compute pass that samples them
- `src/app.rs`: logs the readback's delay; the F key (debug builds)
- `src/gpu/renderer.rs`: the frame order, and draws the posed level each frame

## How it works

What the tilt does to the beam is in [beam](beam.md).

### Placement and model

- **Placement:** on the ice, just past the near shoreline, so the snow on the shore is visible right behind it ([decisions](../decisions.md): Q7).
- **The instrument** is modelled on a 19th-century dumpy level or Y-level:
  - a wooden or brass-bound telescope tube with an objective lens ring and eyepiece;
  - a lengthwise spirit-bubble vial on top of the telescope. It is carried clear of the tube, and drawn long, so it reads at this distance. Its bubble drifts toward the higher end with the pitch, the tilt that moves the beam, which is a period detail and the main way the tilt reads ([decisions](../decisions.md): Q5);
  - levelling screws on a plate;
  - a wooden tripod with three legs, two forward (toward the far shore) and one back, with brass leg clamps and pointed iron feet resting on the ice.
- It's built procedurally from line primitives: cylinders as rings plus longitudinal lines, legs as tapered boxes. Wood grain is suggested with a few dim lines along the legs. The body and legs also get occluders ([line-renderer](line-renderer.md)).
- **Model space:** the origin is the point on the ice under the head, −Z toward the far shore. One `transform` places the model, and `Level::draw` takes a pose, the telescope's axis and the bubble's position each frame, rebuilding the lines and the moving occluders. `Level::feet` are the three foot points in model space, for M4's readback. The tripod stands upright; only the telescope is pitched and turned so that its axis passes through the vane's centre. `Level::lens` is the objective's centre in world space.
- The laser comes out of the objective lens. It's a visual aid, so no period device is drawn for it.

### From ice to tilt

1. **Sample the ice.** Each frame, take the newest [readback](#readback) of the [ice](ice.md) height under the three feet.
2. **Find the pose.** `Plane::through` gives the plane through the three foot heights. The tripod takes that plane's pose, rotating about the ground point between its feet rather than its head: a dropping foot tilts it and sways the head sideways. Only the pitch part changes where the beam points ([beam](beam.md); [decisions](../decisions.md): Miss direction). `wobble_exaggeration` scales the slopes. Below 1 the feet leave the ice by a few centimetres, which doesn't show at this scale.
3. **Smooth it.** Each tilt axis is a damped spring following that slope at a fixed 1/120 s step, both damped equally ([decisions](../decisions.md): Q25). It lags and overshoots slightly. The height follows the feet directly.

The drawn ice is already exaggerated 12× ([ice](ice.md)), so its slopes under the feet reach several degrees: `wobble_exaggeration` is below 1 to keep the beam mostly off the ice.

### Readback

Each frame, after the ice step, `readback.wgsl` samples the drawn ice height under `Scene::feet` and the wind speed 2 m above the ice at the tripod into one `vec4`. `Readback` copies it into the next free of three mappable buffers and asks for it with `map_async`. Nothing waits: if all three are in flight, that frame is skipped, and `Renderer::reading` is the newest result that has arrived. The desktop polls the device each frame; the browser resolves the mapping itself. In a window or a browser it arrives a frame late, at worst 3 during startup. The app logs the delay with the fps every 10 s.

In debug builds, the F key draws a red marker at each foot at its read-back height (`Renderer::foot_markers`; `--feet` in the headless run), to check it against the grid.

## Config / tunables

| Key | File | Default | Effect |
| --- | --- | --- | --- |
| `layout.tripod_inset` | `src/params.rs` | 4.0 | Distance from the near shoreline out onto the ice (m) |
| `layout.instrument_scale` | `src/params.rs` | 3.0 | Size of the tripod and level relative to life |
| `tripod.wobble_exaggeration` | `src/params.rs` | 0.75 | Tripod tilt per tilt of the ice |
| `tripod.frequency` | `src/params.rs` | 1.4 | Spring's natural frequency (Hz) |
| `tripod.damping` | `src/params.rs` | 0.45 | Damping ratio |
| `tripod.bubble_travel` | `src/params.rs` | 0.1 | Bubble movement per degree of pitch, in telescope lengths |
| `lines.wood` | `src/params.rs` | colour `[1.0, 0.58, 0.24]`, intensity 0.5, width 1.2 | Legs and telescope tube |
| `lines.grain` | `src/params.rs` | colour `[1.0, 0.50, 0.20]`, intensity 0.2, width 1.0 | Wood grain |
| `lines.brass` | `src/params.rs` | colour `[1.0, 0.78, 0.28]`, intensity 0.55, width 1.0 | Clamps, rings, plate, screws and vial |
| `lines.iron` | `src/params.rs` | colour `[0.62, 0.66, 0.75]`, intensity 0.5, width 1.1 | The pointed feet |

## Tests

Readback: unit tests that a full ring skips rather than blocks, and that the newest arrival wins. Web (headless Chrome, 60 fps): delay 1 frame, no stutter. Built: unit tests that the pivot, lens and vane centre are in line, and that the feet stand on the ice with two forward. By hand, headless: the tripod and telescope read at 1080p. Tilt: unit tests that the plane passes through the three feet, that a dropped front foot sways the head sideways but tips the beam only vertically, that both axes settle with the same small overshoot, and that hand-edited values stay bounded. By hand, headless and headless Chrome: the pose follows the ice. The bubble is small on screen.

## Changes

- 2026-12-13: Doc created from the initial plan; nothing built yet.
- 2026-12-13: Vertical tilt is damped more strongly than sideways tilt, replacing the beam's vertical clamp ([decisions](../decisions.md): Q8).
- 2026-12-13: The tripod is a rigid body rotating about its feet (two forward, one back); both axes are damped equally, replacing the stronger vertical damping; the vial is lengthwise and reads pitch ([decisions](../decisions.md): Miss direction, Q25).
- 2026-12-14: M2: the tripod and level geometry with occluders, standing on the ice and aimed at the vane.
- 2026-12-14: M4: the readback of the foot heights and the wind speed, and the debug foot markers.

- 2026-12-14: M5: the tripod tilts and rides with the ice, the telescope turns to the beam's aim, and the bubble drifts; the vial is longer and raised.

## Gotchas

- If the readback stutters on the web, evaluate a matching analytic wave function on the CPU at the three feet instead ([roadmap risks](../roadmap.md#risks)).

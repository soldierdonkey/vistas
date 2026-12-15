# Feature map

Every file and folder in this repo, grouped by feature. Each feature name below (kebab-case) is used for its doc (`docs/features/<feature-name>.md`), its CHANGELOG entries, and its commit prefix. See [AGENTS.md](../AGENTS.md).

Paths are repo-relative. **(planned)** marks paths that don't exist yet. Remove the mark in the commit that creates the path.

---

## App shell and tunables

| Feature | Path | What it does |
| --- | --- | --- |
| app-shell | `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml` | The crate (lib `vistas`, bin `vistas-desktop`) and toolchain |
| app-shell | `index.html`, `Trunk.toml` | Web entry: full-viewport canvas and the "WebGPU unavailable" message |
| app-shell | `.github/workflows/pages.yml` | Builds the web page and deploys it to GitHub Pages on each push to `main` |
| app-shell | `src/main.rs`, `src/lib.rs` | Desktop entry; shared app and wasm entry point |
| app-shell | `src/app.rs` | winit `ApplicationHandler`, waiting-for-GPU → entry → running |
| app-shell | `src/platform/mod.rs`, `src/platform/native.rs`, `src/platform/web.rs` | The only platform-specific code |
| app-shell | `src/platform/headless.rs` | Desktop `--headless` run: offscreen frames to a PNG, and the GPU tests |
| app-shell | `src/gpu/mod.rs`, `src/gpu/context.rs` | Device, surface, resize, frame acquisition |
| app-shell | `src/gpu/renderer.rs` | One frame of the scene into any output view |
| app-shell | `src/scene/mod.rs`, `src/scene/camera.rs` | Fixed isometric ortho camera, fit-to-bounds, cursor unprojection |
| tunables | `src/params.rs` | `Tunables`: `Palette` and `Params`, their defaults, and merging `tunables.ron` over them |
| tunables | `src/platform/native.rs`, `src/platform/web.rs` (`TunablesFile`) | The `tunables.ron` watcher (debug desktop builds) and its web no-op |
| tunables | `tunables.ron` (local, ignored by git) | Optional override file for tuning by eye on debug desktop builds |

## Rendering

| Feature | Path | What it does |
| --- | --- | --- |
| line-renderer | `src/gpu/lines.rs`, `shaders/lines.wgsl` | Instanced screen-space lines, core and halo, materials from `Palette`; impact lighting |
| line-renderer | `shaders/occluder.wgsl` | Black depth-only pre-pass for hidden-line removal |
| line-renderer | `shaders/lake.wgsl`, `shaders/segment.wgsl` | WGSL shared between shaders: the lake texture sample and the `Segment` struct |
| post-processing | `src/gpu/targets.rs` | HDR colour (Rgba16Float) and depth targets |
| post-processing | `src/gpu/bloom.rs`, `shaders/bloom.wgsl` | Dual-filter bloom mip chain |
| post-processing | `src/gpu/composite.rs`, `shaders/composite.wgsl` | Bloom mix, exposure, tonemap, vignette and grain, to screen |

## Scene and simulation

| Feature | Path | What it does |
| --- | --- | --- |
| scenery | `src/scene/mod.rs` (`Scene`) | Builds the static scene from `Params::layout` |
| scenery | `src/scene/lake.rs` | Lake SDF, ice grid and shoreline |
| scenery | `src/scene/shore.rs`, `src/scene/trees.rs`, `src/scene/target.rs` | Snow grids, drifts and slope, conifers, the levelling staff and its aim mark |
| scenery | `src/sim/rustle.rs`, `shaders/rustle.wgsl`, `shaders/sway.wgsl` | The trees' sway and rustle, and the snow they shed |
| wind | `shaders/common.wgsl` | Noise, curl noise, and the one wind field function |
| wind | `src/sim/mod.rs`, `src/sim/wind.rs` | Wind uniforms shared with WGSL; stir impulse slots; the seed |
| wind | `src/sim/particles.rs`, `shaders/particles.wgsl` | Particle advection and trail buffers |
| wind | `src/input.rs` | Cursor and touch → stir impulses on the ground |
| ice | `src/sim/ice.rs`, `shaders/ice.wgsl` | Heightfield simulation forced by the wind; static ridges |
| ice | `src/sim/cracks.rs` | Cracks clicked into the ice or natural, chaining, running in stutters, refreezing |
| instrument | `src/scene/level.rs` | Tripod and instrument geometry |
| instrument | `src/sim/tripod.rs` | Foot heights → damped tilt |
| instrument | `src/gpu/readback.rs`, `shaders/readback.wgsl` | Async readback of the three foot heights and the wind speed at the tripod |
| beam | `src/sim/beam.rs` | Soft cap, optional never-hit push, ray cast, beam, flare and sparks |

## Entry screen and sound

| Feature | Path | What it does |
| --- | --- | --- |
| entry-screen | `src/entry/mod.rs` | Click-to-start state, text layout, fade, description string, zoom-in |
| entry-screen | `src/entry/stroke_font.rs` | Single-stroke glyph data → line segments |
| audio | `src/audio/mod.rs` | `cpal` stream, started on the entry click; sim → audio parameter channel |
| audio | `src/audio/synth.rs` | Wind, groan, crackle and rustle voices, the mix and the limiter |

## Tooling and docs

| Feature | Path | What it does |
| --- | --- | --- |
| agent-commands | `AGENTS.md`, `CLAUDE.md`, `.claude/commands/resolve.md` | Contributor rules and the `/resolve` slash command |
| (repo-wide) | `README.md`, `CHANGELOG.md`, `.gitignore` | Project overview, changes, ignore rules |
| (repo-wide) | `tests/shaders.rs` | naga validation of every shader |
| (repo-wide) | `docs/` | These docs: [README.md](README.md) is the index |

## Research notes

None yet. Notes go in `audits/`, with one line each here.

# Contributor docs

Docs for contributors and agents: how the scene works and why. Rules: [AGENTS.md](../AGENTS.md). New feature docs start from [_template.md](_template.md).

- **[vision.md](vision.md):** what the scene is, its composition, and non-goals. Read this first.
- **[architecture.md](architecture.md):** technology choices, the two outputs, the frame pipeline, and the code layout.
- **[decisions.md](decisions.md):** every settled design decision, and the reasons behind the bigger ones.
- **[roadmap.md](roadmap.md):** milestones M0–M8, risks, and ideas for later.
- **[feature-map.md](feature-map.md):** every file and folder in the repo, grouped by feature. Start here to find where something lives.
- **`features/<feature-name>.md`:** one in-depth doc per feature.
- **`audits/`:** research notes not tied to one feature's doc (none yet).
- **[TODO.md](TODO.md):** open multi-step work, with the date added and progress. Each todo's plan lives in `todo/`; the workflow is in [todo/README.md](todo/README.md).

## Terms

Use these words consistently in code, docs and commits.

| Term | Meaning |
| --- | --- |
| scene | Everything drawn: lake, shores, trees, target, tripod and instrument, wind, beam |
| near shore / far shore | The snowy bank behind the tripod (screen bottom-right) and the treeline across the lake (screen top-left) |
| ice | The frozen lake surface, a wobbling heightfield drawn as a grid ([ice](features/ice.md)) |
| instrument | The late-1800s wooden surveyor's level on top of the tripod ([instrument](features/instrument.md)) |
| tripod / feet | The three-legged stand; its three iron feet rest on the ice |
| tilt | The tripod's orientation away from level, driven by the ice under its feet |
| beam | The laser: a straight ray from the instrument's objective lens ([beam](features/beam.md)) |
| landing point | Where the beam first hits something: usually the far shore, rarely the ice or the snow |
| target / levelling staff | The graduated surveyor's staff standing at the far treeline that the instrument is aimed at |
| aim mark | The round red-and-white quartered vane on the staff; its centre is the exact point the instrument aims at |
| forbidden radius | The circle around the aim mark's centre the landing point is never allowed inside; off for now ([beam](features/beam.md)) |
| miss | The distance from the landing point to the aim mark's centre |
| autonomous wind | The wind with no cursor input: base flow, curl-noise turbulence, gusts ([wind](features/wind.md)) |
| stir / impulse | A decaying push of wind the cursor drops where it moves |
| crack / arm / chain | A crack in the ice, clicked or natural; one wandering line of it; and an arm with every arm branched from it, which refreezes as one ([ice](features/ice.md#cracks)) |
| tip / kick | The running end of a growing arm; a ring of downward speed a crack's start, or a tip setting off after a pause, gives the ice |
| trail | A particle's fading polyline of recent positions |
| line | One instanced, screen-space-widened segment, the only thing the line pass draws ([line-renderer](features/line-renderer.md)) |
| occluder | Black, depth-only geometry drawn first so lines behind solid objects are hidden |
| entry screen | The click-to-start screen shown before the scene; the click also starts the audio ([entry-screen](features/entry-screen.md)) |
| voice | One synthesized sound source: the wind, an ice groan, a crackle or a rustle ([audio](features/audio.md)) |
| sway / shake / fleck | A tree's lean with the wind; the shiver a click gives it; a bit of snow it sheds ([scenery](features/scenery.md#motion)) |
| `Palette` / `Params` | The two tunables structs: colours and looks, and physics knobs ([tunables](features/tunables.md)) |
| desktop / web | The two outputs: native window, and wasm drawing to a canvas |

## Feature index

One row per feature. Name = doc filename = CHANGELOG and commit prefix. Paths and details are in [feature-map.md](feature-map.md).

| Feature | Doc | Main path |
| --- | --- | --- |
| app-shell | [features/app-shell.md](features/app-shell.md) | `src/main.rs`, `src/lib.rs`, `src/app.rs`, `src/platform/`, `src/gpu/context.rs`, `src/gpu/renderer.rs`, `src/scene/camera.rs`, `.github/workflows/` |
| tunables | [features/tunables.md](features/tunables.md) | `src/params.rs` |
| line-renderer | [features/line-renderer.md](features/line-renderer.md) | `src/gpu/lines.rs`, `shaders/lines.wgsl`, `shaders/occluder.wgsl`, `shaders/lake.wgsl`, `shaders/segment.wgsl` |
| post-processing | [features/post-processing.md](features/post-processing.md) | `src/gpu/targets.rs`, `src/gpu/bloom.rs`, `src/gpu/composite.rs` |
| scenery | [features/scenery.md](features/scenery.md) | `src/scene/mod.rs`, `src/scene/lake.rs`, `src/scene/shore.rs`, `src/scene/trees.rs`, `src/scene/target.rs`, `src/sim/rustle.rs` |
| wind | [features/wind.md](features/wind.md) | `src/sim/wind.rs`, `src/sim/particles.rs`, `src/input.rs`, `shaders/common.wgsl` |
| ice | [features/ice.md](features/ice.md) | `src/sim/ice.rs`, `src/sim/cracks.rs`, `shaders/ice.wgsl` |
| instrument | [features/instrument.md](features/instrument.md) | `src/scene/level.rs`, `src/sim/tripod.rs`, `src/gpu/readback.rs`, `shaders/readback.wgsl` |
| beam | [features/beam.md](features/beam.md) | `src/sim/beam.rs` |
| entry-screen | [features/entry-screen.md](features/entry-screen.md) | `src/entry/` |
| audio | [features/audio.md](features/audio.md) | `src/audio/` |
| agent-commands | [features/agent-commands.md](features/agent-commands.md) | `AGENTS.md`, `.claude/commands/` |

agent-commands, app-shell, tunables, line-renderer, post-processing, scenery, wind, ice, instrument, beam, entry-screen and audio are built (M0–M8).

# AGENTS.md

Rules for contributors (people and agents) working in this repo. For the project layout see [README.md](README.md).

**Start with [docs/feature-map.md](docs/feature-map.md).** It maps every file to a feature name, so use it to find what a change touches. Keep it current: when you add, move or remove files, or add a feature, update the map and the index in [docs/README.md](docs/README.md) in the same commit.

Settled design decisions are in [docs/decisions.md](docs/decisions.md). If a change would contradict one, ask first. Then update its row.

## Rules

1. **Document every feature.** Each feature gets `docs/features/<feature-name>.md`, created from [docs/_template.md](docs/_template.md). Docs cover behavior, data flow and changes, for contributors.
2. **Update docs after every change.** If you touch a feature's files, update its doc in the same commit.
3. **Map files to changes.** Each feature doc has a **Files** section that lists every relevant path, repo-relative, one per line, in backticks. Add new paths as you touch them.
4. **Keep it greppable and consistent.**
   - Use one kebab-case feature name everywhere: the doc filename, the doc title, the `docs/README.md` index row, the CHANGELOG entry, and the commit prefix.
   - Use exact names in docs (`Palette`, `Params`, `wobble_exaggeration`, `common.wgsl`), not paraphrases.
   - Use the terms in [docs/README.md](docs/README.md#terms) (instrument, landing point, stir, occluder…). Grep for old usages before renaming anything.
   - Put each fact in one place and link to it.
5. **Keep commits small.**
   - One logical change per commit.
   - Stage only the intended files (`git add <paths>`, never `git add -A`).
   - Prefix the message with the feature name, for example `beam: smooth the never-hit correction`. For repo-wide files with no feature, use the file name: `readme:`, `agents:`. For work that spans several features, use `general:`.
   - Docs go in the same commit as the change they describe.
6. **Update the changelog.** For every change a viewer would notice, add a line to the topmost (unreleased) section of [CHANGELOG.md](CHANGELOG.md), starting with the feature name.
7. **Test before committing.**
   - Always run `cargo test`.
   - Both outputs must build: `cargo build` (desktop) and `cargo build --target wasm32-unknown-unknown` (web).
   - If you made a change a viewer would see (anything drawn, simulated, or driven by input):
     - look at it in the desktop window (`cargo run --release`);
     - look at it in the browser (`trunk serve`).
     Look and feel can't be tested automatically, so say what you checked by hand, and on which output.
   - To see a frame without a window, render it headless: `cargo run --release -- --headless` writes `target/headless.png` (size, scale, cursor and output path are flags; see [app-shell](docs/features/app-shell.md#headless-run)). Agents use this instead of screenshotting the user's screen. It shows what is drawn, but not input, live resizing or frame rate, so it doesn't replace the window and browser checks above.
   - If you touched code where speed matters (`src/gpu/`, `src/sim/`, `shaders/`), check that both outputs still run at 60 fps. Record the figure in the feature doc's Changes entry. Note that often headless Chrome is capped at 30 fps. You may need to increase this cap.
   - If a check doesn't exist yet (for example before M0 there is no crate), say so instead of skipping it silently.
8. **Commit once a change works.** When the checks in rule 7 pass, or the user confirms the change works, commit it without waiting to be asked. Follow rule 5. The first line of the message says what changed; the body says why, and how it was tested.
9. **Tunables live in one place.**
   - Every colour, intensity, line width and bloom setting is a field of `Palette`; every physics knob (wind strength, ice stiffness, `wobble_exaggeration`…) is a field of `Params`. Both are in `src/params.rs` ([tunables](docs/features/tunables.md)).
   - Every field has a default compiled into the code, so the web build needs no files.
   - No magic colours or physics constants in Rust or WGSL. Shaders get them through uniforms.
   - When you add a field, list it in the owning feature doc's **Config / tunables** table.

## Checklist before committing

- [ ] Feature doc created or updated; its Files section is current
- [ ] `docs/README.md` index row exists
- [ ] CHANGELOG.md updated (if a viewer would notice)
- [ ] Only the intended files staged; the commit is one logical change
- [ ] Rule 7 checks run on both outputs (or it is stated which didn't apply)
- [ ] New tunables follow rule 9

## Conventions

- Commit directly to `main` unless asked otherwise. **This repo has no remote. Don't add one, and don't push to GitHub, unless the user asks.**
- **Everything is Rust and WGSL.**
  - One crate. `cfg(target_arch = "wasm32")` appears only in `src/platform/` and the entry points (`src/main.rs`, `src/lib.rs`). Everything else, including all shaders, the simulation and the scene, is shared.
  - HTML is only `index.html`: the full-viewport canvas and the "WebGPU unavailable" message.
- **No asset files.** Geometry is procedural, and shaders are embedded with `include_str!`, so the web build fetches nothing.
- **The wind has one definition**, in `shaders/common.wgsl`. Particles and the ice both call it, so the trails always match what the ice does ([wind](docs/features/wind.md)).
- Don't use `std::time::Instant`; it panics under wasm. Use `web-time`.
- Don't edit generated files: `target/`, `dist/`.
- **Where things go:**

  | What | Where |
  | --- | --- |
  | Startup, window, canvas, event loop, GPU device | `src/main.rs`, `src/lib.rs`, `src/app.rs`, `src/platform/`, `src/gpu/context.rs` |
  | `Palette` and `Params` | `src/params.rs` |
  | Render passes (lines, occluders, bloom, composite) | `src/gpu/` |
  | Simulation (wind, particles, ice, tripod, beam) | `src/sim/` |
  | Static scene geometry and the camera | `src/scene/` |
  | Entry screen and its stroke font | `src/entry/` |
  | Audio (`cpal` stream, synthesis) | `src/audio/` |
  | WGSL | `shaders/` |

- Run `cargo` and `trunk` from the repo root.

## Todos

The workflow is in [docs/todo/README.md](docs/todo/README.md). Milestones are todos, and their order is in [docs/roadmap.md](docs/roadmap.md).

- **When given just a todo's path** (for example `docs/todo/app-shell-m0-skeleton.md`): first check whether the todo is fleshed out enough to complete: clear steps, decisions made, nothing left to ask. If it is, complete it. If not, run `/resolve` on it.

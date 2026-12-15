# Vistas: Wind Over the Ice Lake

A real-time 3D scene with a fixed isometric camera, written in Rust with wgpu. Wind blows across a frozen lake. A late-1800s wooden surveyor's level on a tripod, standing on the ice, shines a laser at a levelling staff among the trees on the far shore. The wind makes the ice wobble, the wobbling ice tilts the tripod, and the beam wanders off the mark on the staff.

Everything is drawn as bright lines on black, with synthesized wind and ice sounds behind a click-to-start screen. You can partly steer the wind with the cursor. It runs as a native desktop window and as a web page (the same Rust code compiled to WebAssembly, drawing with WebGPU). What it is and why: [docs/vision.md](docs/vision.md). Changes: [CHANGELOG.md](CHANGELOG.md).

**Status:** the scene is complete on both outputs (M0–M8, [docs/roadmap.md](docs/roadmap.md)). Settled design decisions are in [docs/decisions.md](docs/decisions.md).

## Using it

Click, tap, or press Enter or Space to enter; the sound starts then. Move the cursor or drag a finger to stir the wind. Click the ice to crack it, or near the trees to shake them. M mutes. On the web, `?seed=` repeats a run's wind.

## Repository layout

| Path | What it is |
| --- | --- |
| `src/` | The one crate: platform layer, GPU passes, simulation, scene, entry screen and audio (see [architecture](docs/architecture.md#code-layout)) |
| `shaders/` | WGSL, embedded with `include_str!` |
| `index.html`, `Trunk.toml` | Web entry point |
| `.claude/commands/` | Claude Code slash commands (`/resolve`). See [agent-commands](docs/features/agent-commands.md). |
| `docs/` | Contributor docs. See [docs/README.md](docs/README.md). |
| `CHANGELOG.md` | Changes a viewer would notice, newest first. |

For a map of every file and the feature it belongs to, see **[docs/feature-map.md](docs/feature-map.md)**.

Build output (`target/`, `dist/`) is not tracked (see [.gitignore](.gitignore)).

## Getting started

```sh
cargo install trunk                                # once
rustup target add wasm32-unknown-unknown           # once

cargo run --release                                # desktop window
trunk serve                                        # web page on http://127.0.0.1:8080 (needs a WebGPU browser)
cargo run --release -- --headless                  # no window: render to target/headless.png (see app-shell)
cargo test
trunk build --release                              # the web page, into dist/
```

## Workflow

- Commit directly to `main`. The repo has no remote; nothing is pushed unless the user asks.
- Contributors, both people and agents: read [AGENTS.md](AGENTS.md) for the documentation, testing, and commit rules.

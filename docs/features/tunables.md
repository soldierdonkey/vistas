# tunables

Two structs hold every number that is set by eye: `Palette` (colours and looks) and `Params` (physics and layout). Built in M1; M2 added `Params::layout` and the scene's materials; debug desktop builds hot-reload both from `tunables.ron`.

## Files

- `src/params.rs`: `Tunables` (`Palette` + `Params`), their defaults, and `Tunables::from_ron`
- `src/platform/native.rs`, `src/platform/web.rs`: `TunablesFile`, the `tunables.ron` watcher (desktop) and its no-op (web)
- `src/app.rs`: applies changed tunables each frame (`Running::reload_tunables`)
- `tunables.ron` (local, ignored by git): optional override file read by debug desktop builds

## How it works

- `Palette` holds every colour, intensity, line width and bloom setting. Later it gets per-layer intensity budgets (ice, snow, wood, particles, beam), so the layers don't blur together under bloom ([roadmap risks](../roadmap.md#risks)). Nested structs group it: `lines` (one `LineMaterial` per line category), `glow`, `bloom`, then `exposure`, `grain`, `vignette`, `shore_fade` and `full_width_zoom`.
- `Params` holds every physics and layout knob. `layout` (`Layout`) places the static scene. `wind`, `stir`, `particles` and `seed` drive the [wind](wind.md), and `ice` the [ice](ice.md). `tripod` drives the [instrument](instrument.md)'s tilt and `beam` the [beam](beam.md)'s aim.
- Both have defaults compiled into the code (`Default`), so the web build needs no files.
- **`tunables.ron`.** Debug desktop builds (`cfg!(debug_assertions)`) watch `tunables.ron` in the repo root (found through `CARGO_MANIFEST_DIR`, so the working directory doesn't matter). `TunablesFile::poll` checks the file's modified time at most once a second, and returns its text when the file changed, or an empty string when it was deleted. `Running::reload_tunables` calls it every frame, before drawing, and so only while the window is drawing. The file looks like:

  ```ron
  (
      palette: (exposure: 1.2, bloom: (intensity: 0.6), lines: (ice: (width: 2.0))),
      params: (layout: (tree_count: 100)),
  )
  ```

- **Parsing.** `Tunables::from_ron` parses the file as a RON value, deep-merges it over the defaults (serialized to a RON value), then deserializes the result. Any field the file leaves out, at any depth, keeps its default. Plain `#[serde(default)]` is not enough for this: it would fill `lines: (ice: (width: 2.0))` from `LineMaterial::default()` rather than the ice's own colour. Every struct still derives `serde` with `#[serde(default, deny_unknown_fields)]`. Unknown fields are errors, so a typo isn't silently ignored. An empty file, or a deleted one, means all defaults. On a parse error the app logs a warning and keeps the last good values.
- To keep a tuned value, copy it into the defaults in `src/params.rs`. The file is a local scratchpad, ignored by git.
- Release builds and the web build read no file and have no UI (`TunablesFile` does nothing): they use only the compiled defaults.
- The headless run reads no `tunables.ron` either, so its renders and the GPU tests are repeatable. `--tunables PATH` applies a file explicitly ([app-shell](app-shell.md#headless-run)); agents tune by eye that way.
- If editing the file gets painful, an egui panel behind a `dev-ui` Cargo feature, toggled with a key, could edit the same structs and save to the same `tunables.ron` ([decisions](../decisions.md): Q21). Not built.
- Particle count and bloom resolution can change at runtime, so the web build can scale down. Bloom's `levels` and `resolution_scale` already do ([post-processing](post-processing.md)).
- The seed for the autonomous randomness is `Params::seed`; on the web, `?seed=` in the URL overrides it. Without one, every run is different ([decisions](../decisions.md): Q16).

Each field is listed in the **Config / tunables** table of the feature that uses it ([AGENTS.md](../../AGENTS.md) rule 9).

## Config / tunables

None of its own. `Palette`'s fields so far are listed in [line-renderer](line-renderer.md#config--tunables) (`lines`, `glow`) and [post-processing](post-processing.md#config--tunables) (`bloom`, `exposure`, `grain`, `vignette`). `Params::wind`, `stir`, `particles`, `seed` and `Palette::trail` are in [wind](wind.md#config--tunables). `Params::ice`, `stir.tap_slop`, `stir.tap_time`, `lines.ridge`, `lines.crack`, `crack_flash` and `crack_tip` are in [ice](ice.md#config--tunables). `Params::tripod` is in [instrument](instrument.md#config--tunables); `Params::beam`, `Palette::impact` and the beam's materials are in [beam](beam.md#config--tunables). `Params::audio` is in [audio](audio.md#config--tunables). `Palette::entry` and `lines.text` are in [entry-screen](entry-screen.md#config--tunables). `Params::layout` and `shore_fade` are in [scenery](scenery.md#config--tunables) and [instrument](instrument.md#config--tunables).

| Key | File | Default | Effect |
| --- | --- | --- | --- |

## Tests

- `src/params.rs` unit tests (`cargo test`): a partial override changes only the fields it sets, nested ones included; empty input and `()` give the defaults; unknown fields and broken syntax are errors; the defaults survive a round trip through RON.
- `src/platform/native.rs` unit tests: `TunablesFile` reports nothing before the file exists, then its text, nothing while it's unchanged, the new text after a change, and an empty string after deletion; it waits its interval between checks.
- By hand, headless: `--tunables` with a grid colour, exposure and bloom override changes the frame; a typo fails with "Unexpected field named `exposur`".
- By hand, debug desktop window: editing `tunables.ron` changes colours and bloom live (checked by the owner).

## Changes

- 2026-12-13: Doc created from the initial plan; nothing built yet.
- 2026-12-13: Tuning mechanism settled: `serde` plus a hot-reloaded `tunables.ron`, with an egui panel only if needed; staff, vane and forbidden-radius fields listed ([decisions](../decisions.md): Q21, Q22).
- 2026-12-13: Seed, scale and stir-cap fields listed ([decisions](../decisions.md): Q4, Q11, Q16).
- 2026-12-14: M1: `Palette` with the line materials, glow, bloom, exposure, grain and vignette; an empty `Params`; `tunables.ron` hot-reload on debug desktop builds, merged over the defaults at any depth.
- 2026-12-14: M2: `Params::layout`; a change to `Params` rebuilds the scene.
- 2026-12-14: M4: `Params::ice`, the ice fields of `layout`, the ridge and crack materials and `crack_flash`.
- 2026-12-14: M3: `Params::wind`, `stir`, `particles` and `seed`; `Palette::trail` and the particle material. Only a `layout` change rebuilds the scene.

- 2026-12-14: M6: `Palette::entry` and `lines.text`.
- 2026-12-14: M5: `Params::tripod`, `Params::beam` and `Palette::impact`.
- 2026-12-14: M7: `Params::audio`.

## Gotchas

- Fixed-size arrays such as `colour` are RON tuples: `colour: (1.0, 0.3, 0.2)`. They're replaced whole, not merged.
- The window only polls while it's drawing. A hidden or minimised window doesn't pick up changes until it's visible again.
- Palette is not a design question ([decisions](../decisions.md)): pick a value, then adjust by eye.

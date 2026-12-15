# post-processing

The HDR render targets, bloom, and the final composite to the screen: exposure, tonemap, vignette and grain. Built in M0 (targets, tonemap) and M1 (bloom and the rest).

## Files

- `src/gpu/targets.rs`: `Targets`, the HDR colour (`Rgba16Float`) and depth (`Depth32Float`) targets
- `src/gpu/bloom.rs`, `shaders/bloom.wgsl`: `Bloom`, the dual-filter mip chain
- `src/gpu/composite.rs`, `shaders/composite.wgsl`: `Composite`, bloom mix, exposure, tonemap, vignette and grain to the surface

## How it works

Passes 3 and 4 of the [frame pipeline](../architecture.md#frame-pipeline). `Renderer::render` calls `Bloom::prepare` every frame; when the chain is rebuilt, it calls `Composite::bind` with the new views.

- **Targets.** The [line-renderer](line-renderer.md) draws into an `Rgba16Float` colour target with a `Depth32Float` depth buffer, so additive lines can go well above 1.0. Both are full resolution in physical pixels, and `Renderer::resize` recreates them.
- **Bloom.** The dual filter (Bjørge, SIGGRAPH 2015) with one texture per level. Level 0 is `bloom.resolution_scale` of the HDR target, and each next level is half the one before, up to `bloom.levels` levels; the chain stops early before a level would be under 2 px on a side. The down passes run from the HDR target to the smallest level: the centre tap × 4 plus four diagonal taps half a target texel away, ÷ 8, which at a 2× step reads a 4 × 4 footprint. The up passes run back from the smallest level, each adding a tent of 8 taps (`bloom.radius` source texels for the diagonals, twice that on the axes) into the next larger level with additive blending. Level 0 ends up holding the sum of all levels. No threshold: everything blooms in proportion to its brightness. `Bloom::prepare` rebuilds the chain whenever the target size, `levels` or `resolution_scale` change, so all three can change at runtime (for the web). `Renderer::resize` also calls `Bloom::invalidate`: the new targets need new bind groups even if their size is the one the chain was last built for, which happens after resizing away and back with no frame drawn in between.
- **Composite.** A fullscreen triangle reads the HDR target with `textureLoad` (same size, so no sampler) and samples level 0 of the bloom with a linear sampler. It then:
  1. adds the bloom × `bloom.intensity` ÷ the number of levels summed, so the glow keeps its brightness when the level count changes;
  2. multiplies by `exposure`;
  3. tonemaps with Narkowicz's ACES fit (chosen over extended Reinhard in M1; see Changes);
  4. darkens toward the corners: × (1 − `vignette` · r²), where r is 0 at the centre and 1 in the corners;
  5. adds grain: a PCG hash per pixel and frame, ± `grain` / 2 in display space (gamma 2.2), so it's even from dark to light; it also dithers the bloom's gradients;
  6. writes linear colour to the sRGB output view.

  The [entry-screen](entry-screen.md)'s dimming is not here but in the [line-renderer](line-renderer.md), so the text stays bright.

## Config / tunables

All in `Palette` (`src/params.rs`, [tunables](tunables.md)).

| Key | File | Default | Effect |
| --- | --- | --- | --- |
| `bloom.intensity` | `src/params.rs` | 0.6 | How much bloom is added to the scene |
| `bloom.radius` | `src/params.rs` | 1.0 | Spread of the upsample filter in texels of each level; 1 is the plain dual filter |
| `bloom.levels` | `src/params.rs` | 6 | Number of levels; more levels give a wider glow |
| `bloom.resolution_scale` | `src/params.rs` | 0.5 | Size of the first level relative to the HDR target; lower it to save GPU time |
| `exposure` | `src/params.rs` | 1.0 | Multiplies the HDR scene before the tonemap |
| `grain` | `src/params.rs` | 0.03 | Amplitude of the film grain, in display units |
| `vignette` | `src/params.rs` | 0.35 | How much the corners darken: 0 none, 1 black |

## Tests

- `src/gpu/bloom.rs` unit test (`cargo test`): level sizes halve from the scale, and a small target gets fewer levels, never a zero-sized one.
- `src/platform/headless.rs` GPU test: after resizing away and back with no frame between, the picture still changes.
- By hand, headless (desktop, Apple M3): the axes and block edges glow and the grid stays crisp at 1280 × 800 and 2560 × 1600; an override of `bloom.levels`, `bloom.intensity` and `exposure` through `--tunables` changes the frame as expected.
- By hand, web (headless Chrome over CDP, DPR 2): the same look as the desktop's headless run, at 60 fps.
- Earlier, M0: the debug axes at intensity 4.0 came out near-white but still tinted, on the desktop and in Chrome.

## Changes

- 2026-12-13: Doc created from the initial plan; nothing built yet.
- 2026-12-13: M0: HDR colour and depth targets, and a tonemap-only composite (ACES fit) into an sRGB view of the surface.
- 2026-12-14: M1: dual-filter bloom, and the bloom mix, exposure, vignette and grain in the composite, all from `Palette`. Kept the ACES fit after comparing it by eye with extended Reinhard (white point 4): Reinhard washed the blue grid to grey and flattened the glow, while ACES keeps the blacks deep, the grid's cold blue, and white-hot cores. Frame time with the line pass (headless, Apple M3, no vsync): about 2.9 ms at 2560 × 1600. Chrome: 60 fps at 2560 × 1314.

- 2026-12-14: Fixed a frozen picture: after resizing A → B → A with no frame drawn in between, bloom and composite kept reading the old HDR target. Web (headless Chrome, the page in an iframe hidden, resized and shown again): the picture keeps moving; the browser did not hit the bug before the fix either.
- 2026-12-14: M8: bloom is the biggest cost of a frame. Desktop, headless at 2940×1800: about 5.5 ms as it is, 2.7 ms with 1 level at a quarter resolution. Left as it is, well within 60 fps.

## Gotchas

- Bloom adds very little haze by itself; on dense grids, most of it comes from the line halos ([line-renderer](line-renderer.md#gotchas)). Tune `glow` before `bloom` when a layer turns to mush.

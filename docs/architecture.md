# Architecture

How the pieces fit. Each feature has its own doc with the details. This page covers only the choices and the connections between the pieces.

## Technology choices

Rust and wgpu ([decisions](decisions.md)).

| Crate | Purpose |
| --- | --- |
| `wgpu` | Rendering and compute. Uses Metal on macOS and WebGPU in the browser. |
| `winit` | Window and event loop. Also drives a canvas on the web. |
| `glam` | Math |
| `serde`, `ron` | `Palette` and `Params` (de)serialization, for the `tunables.ron` hot-reload on debug desktop builds ([tunables](features/tunables.md)) |
| `bytemuck` | Buffer casting |
| `web-time` | Timing that works the same on desktop and in the browser (`std::time::Instant` panics under wasm) |
| `log`, `env_logger` / `console_log` | Diagnostics on desktop and on the web |
| `cpal` | Audio output: CoreAudio on macOS, WebAudio in the browser ([audio](features/audio.md)) |
| `pollster` *(desktop only)* | Blocking on async GPU setup |
| `wasm-bindgen`, `wasm-bindgen-futures`, `web-sys` *(web only)* | Browser glue |
| `console_error_panic_hook` *(web only)* | Readable panics in the browser console |

## Two outputs, one codebase

- One crate, with `cfg(target_arch = "wasm32")` limited to a thin platform layer: startup, the async GPU setup, and canvas sizing. Everything else is shared, including all shaders, the simulation and the scene.
- **Desktop:** `cargo run --release`.
- **Web:** `trunk serve`. It produces `index.html`, which holds a full-viewport `<canvas>`, plus the `.wasm` and JS glue.
- **GPU setup is async on both.** On the web it can't block, so it runs through `spawn_local`. The app is structured as "waiting for the GPU" followed by "running" from day one ([app-shell](features/app-shell.md)).
- **No asset files.** All geometry is procedural and all shaders are embedded with `include_str!`, so there's nothing to fetch on the web.
- **Input** comes from winit's cursor events on both platforms. Touch-drag on the web maps to the same stirring input ([decisions](decisions.md): Q9).
- **High-DPI:** respect the window scale factor on desktop and `devicePixelRatio` on the web. Line widths are set in logical pixels.
- **Canvas size (web):** the canvas is sized from its own client size through a `ResizeObserver`, times `devicePixelRatio`, not from the window. The page is full-viewport by default and also works inside an iframe ([decisions](decisions.md): Q2).
- **Entry screen and audio:** browsers only play audio after a user gesture, so both outputs start on a click-to-start screen drawn in the canvas; that click starts the `cpal` stream ([entry-screen](features/entry-screen.md), [audio](features/audio.md)).
- **Both outputs build from M0 onward.** Every milestone is only done when it works in both the desktop window and the browser.

### The web needs WebGPU

- The particles and the ice simulation use compute shaders, and WebGL2 has none. The web build therefore requires WebGPU, which Chrome, Edge, Safari and Firefox now ship.
- If WebGPU is unavailable, the page shows a short message instead of a black canvas.
- A WebGL2 fallback would need CPU versions of the particles and the ice. That's out of scope; it's listed under [roadmap Later](roadmap.md#later) ([decisions](decisions.md): Q1).

## Frame pipeline

```
[input]   cursor → wind "stir" impulses                                  (wind)
[compute] wind field → particle advection → ice heightfield step         (wind, ice)
[readback] ice height under the 3 tripod feet + wind speed at the tripod (tiny async read, 1–2 frames late)
[CPU]     tripod rigid-body update → instrument orientation → beam ray → landing point
   │                                                                     (instrument, beam)
[CPU]     wind speed at the tripod + kicks of the ice → audio thread (lock-free)   (audio)
[pass 1] occluder pre-pass: solid geometry in pure black, depth write only
   │      (tree trunks, level body, tripod legs, ground). This gives hidden-line
   │      removal, so lines behind solid objects are hidden.         (line-renderer)
   │
[pass 2] line pass into an HDR target (Rgba16Float), additive blend, depth test, no depth write
   │      grids, scene wireframes, particle trails, beam core         (line-renderer)
   │
[pass 3] bloom: downsample/upsample mip chain (dual-filter style)      (post-processing)
   │
[pass 4] composite + tonemap + light grain/vignette → screen          (post-processing)
         (on the entry screen, pass 2 dims the scene's lines and draws the
          stroke-font text over them)                                  (entry-screen)
```

## Code layout

The feature each path belongs to is in [feature-map.md](feature-map.md).

```
vistas/
  Cargo.toml
  index.html           web entry: full-viewport canvas + the failure messages
  Trunk.toml
  src/
    main.rs            desktop entry (bin vistas-desktop)
    lib.rs             shared app; wasm entry point (#[wasm_bindgen(start)])
    app.rs             winit ApplicationHandler, waiting-for-GPU → entry → running states
    platform/
      mod.rs           picks native or web
      native.rs        pollster, env_logger, window creation
      headless.rs      desktop --headless: offscreen frames to a PNG
      web.rs           canvas lookup, spawn_local, console_log, WebGPU check (canvas sizing: winit's ResizeObserver)
    params.rs          Palette + Params structs and their defaults
    input.rs           cursor/touch → ice-plane point → wind impulses
    entry/
      mod.rs           click-to-start state, text layout, fade, optional zoom-in
      stroke_font.rs   single-stroke glyph data → line segments
    audio/
      mod.rs           cpal stream, sim → audio parameter channel
      synth.rs         wind, ice and rustle voices
    gpu/
      context.rs       device, surface, resize handling
      renderer.rs      one frame of the scene into any output view
      targets.rs       HDR colour + depth targets
      lines.rs         instanced line renderer
      bloom.rs
      composite.rs
      readback.rs      async readback of the 3 tripod-foot heights + wind at the tripod
    sim/
      wind.rs          params shared with WGSL, impulse slots
      particles.rs     compute dispatch + trail buffers
      ice.rs           heightfield sim
      cracks.rs        cracks in the ice
      rustle.rs        tree sway, rustle and shed snow
      tripod.rs        foot heights → damped tilt
      beam.rs          ray cast to the far shore
    scene/
      camera.rs        fixed isometric ortho, fit-to-bounds, unproject cursor
      lake.rs          lake SDF + ice grid
      shore.rs         snow grids, drifts
      trees.rs
      level.rs         tripod + instrument geometry
      target.rs        levelling staff + aim mark
  shaders/
    common.wgsl        noise, curl noise, wind field fn
    lake.wgsl          lake texture sample, shared
    segment.wgsl       line segment struct, shared
    lines.wgsl
    occluder.wgsl
    particles.wgsl
    ice.wgsl
    rustle.wgsl
    sway.wgsl
    readback.wgsl
    bloom.wgsl
    composite.wgsl
```

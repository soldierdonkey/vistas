# app-shell

The crate, the two outputs, the event loop, the GPU device, the fixed isometric camera with cursor unprojection, and the desktop's headless run. Built in M0. Since M1 everything is drawn through the [line-renderer](line-renderer.md), with the [scenery](scenery.md) since M2.

## Files

- `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`: the crate (lib `vistas` + bin `vistas-desktop`) and the toolchain
- `index.html`, `Trunk.toml`: web entry, full-viewport `<canvas id="vistas">`, title, description, inline SVG favicon, and the messages (no WebGPU, graphics stopped, no script)
- `.github/workflows/pages.yml`: builds the web page and deploys it to GitHub Pages ([below](#deploying-to-github-pages))
- `src/main.rs`: desktop entry
- `src/lib.rs`: module tree, `run()`, and the wasm entry point (`#[wasm_bindgen(start)]`)
- `src/app.rs`: winit `ApplicationHandler`, waiting-for-GPU → entry → running states, cursor tracking, occlusion, fps log, applying `tunables.ron` ([tunables](tunables.md))
- `src/platform/mod.rs`: picks `native` or `web`; both expose the same items
- `src/platform/native.rs`: `pollster`, `env_logger`, window creation, the `--headless` switch, the `tunables.ron` watcher ([tunables](tunables.md))
- `src/platform/headless.rs`: desktop only; `--headless` renders frames offscreen to a PNG, and the GPU tests
- `src/platform/web.rs`: canvas lookup, `spawn_local`, `console_log`, the WebGPU check and the "WebGPU unavailable" switch
- `src/gpu/mod.rs`: the `gpu` module tree
- `src/gpu/context.rs`: instance, adapter, device, surface, resize, frame acquisition
- `src/gpu/renderer.rs`: `Renderer`, one frame of the scene into any output view, through every pass
- `src/scene/mod.rs`: the `scene` module tree
- `src/scene/camera.rs`: fixed isometric ortho camera, fit-to-bounds, cursor unprojection

## How it works

The stack and the reasons are in [architecture](../architecture.md#two-outputs-one-codebase).

- **Entry points.** `src/main.rs` (bin `vistas-desktop`) calls `vistas::run()`. On the web, `start()` in `src/lib.rs` is the `#[wasm_bindgen(start)]` entry and calls the same `run()`. Each goes to `platform::run()`, which builds the winit `EventLoop<UserEvent>` and hands it an `App`. The bin isn't named `vistas` because on wasm its output would collide with the lib's `vistas.wasm`; `index.html` selects the lib with `data-target-name="vistas"`.
- **Startup.** `App::resumed` creates the window (`platform::window_attributes()`: a 1280×800 logical window on the desktop, the existing canvas on the web) and starts GPU setup through `platform::spawn`. That's `pollster::block_on` on the desktop and `spawn_local` on the web, so the app starts in `State::WaitingForGpu` on both outputs. Setup ends with `UserEvent::GpuReady(Running)` or `UserEvent::GpuFailed`. The app then shows the [entry-screen](entry-screen.md) (`Running::entry`) over the live scene until a click, tap or key enters, and runs.
- **Platform layer.** `cfg(target_arch = "wasm32")` appears only in `src/platform/` and the entry points. Shared code reaches platform differences through `platform::BACKENDS`, `platform::check_gpu()`, `platform::spawn()` and `platform::gpu_unavailable()`.
- **GPU context.** `GpuContext::new` creates an instance with `platform::BACKENDS` (native backends on the desktop, `BROWSER_WEBGPU` only on the web), then a surface for the window, a high-performance adapter compatible with it, and a device with WebGPU's default limits (`Limits::default().using_resolution(..)`, so the desktop can't use more than the browser allows). The surface uses an sRGB format where the platform offers one. The web canvas is `Bgra8Unorm`, so there it's configured with a `Bgra8UnormSrgb` view format, and every frame is rendered through an sRGB view: shaders always write linear colour. Present mode is `AutoVsync`.
- **Frames.** `GpuContext::acquire` returns `Acquired::Frame`, `Skip` or `Occluded`. An outdated or suboptimal surface is configured again at the next `acquire`, never while a frame is held, which wgpu treats as fatal; a lost surface is made again from the window. After 3 skips in a row the app waits 100 ms between tries instead of spinning. A size past the GPU's largest texture is clamped. While the window is hidden, wgpu's Metal backend returns `Occluded` immediately instead of waiting for vsync, so the app stops requesting redraws until winit sends `WindowEvent::Occluded(false)`. `Renderer::render` draws the frame with the `Palette` it's given. It owns the [line-renderer](line-renderer.md), the [post-processing](post-processing.md) targets, bloom and composite, and the camera, and knows nothing about the surface. The app logs presented frames per second and the seconds simulated every 10 s.
- **Lost device.** `context::watch_for_loss` sets a flag from wgpu's device-lost callback, and `Running::render` checks it each frame, since wgpu otherwise only refuses frames. `platform::gpu_lost` then decides. The desktop builds the context and renderer again, keeping the tunables, the entry screen, the audio and the mute state (`Carried`); the simulation starts over. It gives up after 3 losses, each within 60 s of the last. The web puts `class="gpu-lost"` on `<body>`, which shows a message with a Reload button over the last frame. In a debug desktop build, L destroys the device to try this.
- **High-DPI.** The surface, the targets and the camera all work in physical pixels. On the desktop that's the window's inner size. Line widths, including the cursor ring's, are set in logical pixels and multiplied by the window's scale factor.
- **Canvas size (web).** winit's web backend watches the canvas's own client size with a `ResizeObserver` (the device-pixel content box, or CSS size × `devicePixelRatio` where that's unsupported) and sends `Resized` in physical pixels. Configuring the surface then sets the canvas's backing size. Because it follows the canvas, not the window, the page works full-viewport and inside an iframe ([decisions](../decisions.md): Q2). `src/platform/web.rs` adds no observer of its own.
- **WebGPU check.** `platform::check_gpu()` on the web runs `wgpu::util::is_browser_webgpu_supported()`. If that fails, or no adapter is found, `gpu_unavailable` puts `class="no-webgpu"` on `<body>`, which hides the canvas and shows the message in `index.html`. Without JavaScript a `<noscript>` message shows instead. There's no WebGL2 fallback ([decisions](../decisions.md): Q1). On the desktop, a GPU failure is logged and the app quits.
- **World axes.** Right-handed, Y up, ground (ice) plane at `y = 0`. The near shore is toward +Z and the far shore toward −Z. The autonomous wind blows along +X ([decisions](../decisions.md): World axes, Q13).
- **Camera.** `Camera` is orthographic and true isometric: it looks along `(1, −1, −1)`, a 35.26° pitch. It's locked: no zoom, pan or rotate (Q13), except that the [entry-screen](entry-screen.md) frames closer (`Camera::set_zoom`) and eases out on entering. On screen, +X runs bottom-left → top-right, −Z (toward the far shore) runs bottom-right → top-left, and +Y runs straight up. `Camera::resize` re-fits the ortho extent to the scene bounds (`Aabb`) at any aspect ratio. It projects the eight corners into view space and grows whichever half-extent has slack, so the bounds are centred and touch the edges on one axis, with black filling the rest: no letterbox, no crop (Q2). The near and far planes are fitted to the bounds as well. The bounds come from `Scene::build` ([scenery](scenery.md#framing)).
- **Cursor unprojection.** `Camera::unproject_to_ground(cursor_px)` turns a cursor position (physical pixels from the top-left) into NDC and unprojects it at depth 0 and 1. With an orthographic camera every pixel is a parallel ray, so the point on `y = 0` is an exact ray–plane intersection, and it works anywhere on the plane, including outside the scene bounds. `Camera::unproject_to_surface` marches the same ray against the terrain; [wind](wind.md) uses that for stirring. `Camera::project` is the inverse, used by the tests.
- **Headless run.** See [below](#headless-run).
- **Input and time.** `Pointer` (`src/input.rs`) turns cursor and touch events into one position. `Running` passes it to `Renderer::render` with the time since the last frame, at most 50 ms, so the [wind](wind.md) carries on after a stall instead of leaping.

### Headless run

`vistas-desktop --headless` renders frames offscreen, with no window, and writes the last one to a PNG. It exists so agents and tests can check what the scene looks like without a display or a screenshot of the user's screen. It's desktop only, so it lives in `src/platform/headless.rs`.

```sh
cargo run --release -- --headless                                  # target/headless.png, 1280x800
cargo run --release -- --headless --size 500x900 --scale 2 --cursor 250,700 --out /tmp/tall.png
```

| Flag | Default | Meaning |
| --- | --- | --- |
| `--size WxH` | `1280x800` | Viewport in logical pixels |
| `--scale F` | `1` | Device pixel ratio; the PNG is `size × scale` pixels |
| `--cursor X,Y` | none | Cursor in logical pixels from the top-left |
| `--drag X,Y` | none | Sweep the cursor from `--cursor` to here and back, one way a second, to stir the wind |
| `--click X,Y[@N]` | none | Click there, in logical pixels, before frame N (default 0), to crack the ice ([ice](ice.md#cracks)); repeatable |
| `--frames N` | `1` | Frames to simulate and render before saving. Trails need a few hundred to fill |
| `--fps N` | `60` | Frames per simulated second, 20–240 |
| `--sequence DIR` | none | Save every frame to `DIR` as `frame_00000.png` and on, and the sound as `DIR/audio.wav`; `--out` is not written |
| `--entry` | off | Show the [entry-screen](entry-screen.md) instead of the running scene; the cursor doesn't reach the scene, and there is no way to enter |
| `--feet` | off | Mark the read-back ice height at the tripod's feet ([instrument](instrument.md#readback)) |
| `--out PATH` | `target/headless.png` | PNG to write; folders are created |
| `--tunables PATH` | none | A `tunables.ron`-style file applied over the compiled-in defaults ([tunables](tunables.md)) |

`platform::run` checks the command line before it builds the event loop. Without `--headless` the window opens as usual, and with a bad option it prints the usage and exits with code 2. `headless::render` creates an instance and a device with no surface (`context::request_device(.., None)`), renders through the same `Renderer` as the window into an `Rgba8UnormSrgb` texture, waiting for the GPU after each frame as vsync would, and copies it back to the CPU, unpadding the rows from 256-byte alignment. It uses the compiled-in tunables, or `--tunables` over them, with wind seed 1, but never `tunables.ron` on its own, so renders and tests are repeatable. `headless::run` saves the PNG and returns the exit code: 0, or 1 if the GPU, the readback or the `--tunables` file failed.

To capture a video, render a sequence and encode it with `ffmpeg` (an external tool, not a dependency). The sound is rendered offline by `audio::Offline`, through the same channel as the live stream. A 20 s capture at 1920×1200 takes a few minutes, mostly writing PNGs.

```sh
cargo run --release -- --headless --size 1280x800 --scale 1.5 --frames 1200 \
  --cursor 420,430 --drag 900,520 --click 760,500@300 --click 330,230@600 --sequence target/video/frames
ffmpeg -framerate 60 -i target/video/frames/frame_%05d.png -i target/video/frames/audio.wav \
  -c:v libx264 -crf 18 -pix_fmt yuv420p -c:a aac -b:a 192k -shortest target/video/vistas.mp4
```

With `--frames N` and no vsync, the difference in run time between N frames and 1 frame gives the GPU cost per frame. In M1 that's about 2.9 ms at 2560 × 1600 on an Apple M3.

### Deploying to GitHub Pages

`.github/workflows/pages.yml` runs on every push to `main`, or by hand from the Actions tab. It installs the toolchain from `rust-toolchain.toml` and a pinned Trunk, runs `trunk build --release --locked`, and deploys `dist/`. A project site is served under `/<repo>/`, so the build passes the Pages base path as `--public-url`. It doesn't run `cargo test`.

It needs a GitHub remote, and Settings → Pages → Source set to "GitHub Actions" once; the workflow's token can't turn Pages on.

## Config / tunables

None of its own. The scene bounds follow `Params::layout` ([scenery](scenery.md#config--tunables)).

| Key | File | Default | Effect |
| --- | --- | --- | --- |

## Tests

- `src/scene/camera.rs` unit tests (`cargo test`): true-isometric pitch; on-screen directions of +X, −Z and +Y; the fit keeps every corner on screen, centred and tight, at five aspect ratios; world units are square on screen; unprojection inverts projection on the ground, including off the bounds.
- By hand, desktop (Apple M3, 2× display): the window opens at 2560×1600 physical; axes, grid and dot are drawn and tonemapped; 60 fps presented, about 16% CPU; no spinning while occluded.
- By hand, web (headless Chrome 159 over CDP, its own profile, `--enable-unsafe-webgpu`): the canvas backing size is the client size × DPR at DPR 1 and 2, and it follows resizes; the camera re-fits; it works inside a 600×400 iframe; the dot sits under the mouse; 60 fps; the "WebGPU unavailable" message shows when `navigator.gpu` is missing.
- `src/platform/headless.rs` tests (`cargo test`, on the GPU): flag parsing; the cursor ring surrounds the cursor at scale 1 and 2, is absent without a cursor, and still shows over ground outside the scene bounds. With no GPU adapter the GPU tests print "skipping" and pass.
- By hand, headless: renders at 1280×800, 500×900 @2× and 900×300 match the desktop window and the web page.
- `src/gpu/context.rs` test: a destroyed device is reported lost.
- `an_hour_long_soak` in `src/gpu/renderer.rs` (ignored; run with `cargo test --release soak -- --ignored --nocapture`): an hour of frames with stirring and clicks, checking the readback, ice and trails for NaN, and the ice and wind for drift.
- By hand, web (headless Chrome over CDP): 200 quick resizes, including 1×1 and 9000 px wide; a minute behind another tab (drawing stops, and simulated time doesn't jump); `GPUDevice.destroy()` shows the reload message.
- By hand, desktop: drag-resizing the window re-fits the camera and the dot keeps following the cursor (checked by the owner).

## Changes

- 2026-12-13: Doc created from the initial plan; nothing built yet.
- 2026-12-13: Added the entry state between waiting-for-GPU and running ([decisions](../decisions.md): Q17).
- 2026-12-13: The web canvas is sized with `ResizeObserver` so it also works in an iframe; projection and resize behaviour settled ([decisions](../decisions.md): Q2, Q13).
- 2026-12-13: M0 skeleton built: both outputs, async GPU setup, the isometric camera with fit-to-bounds and cursor unprojection, and the throwaway debug scene. The far shore is world −Z (see World axes in [decisions](../decisions.md)). 60 fps on desktop (M3, 2560×1600) and in Chrome.
- 2026-12-13: Added the headless run (`--headless`) and GPU tests through it, at the owner's request.
- 2026-12-13: M0 done: drag-resizing the desktop window checked by the owner; the M0 todo is closed.
- 2026-12-14: M1: the throwaway debug scene is gone; `Renderer` draws through the line renderer, bloom and the new composite, with the `Palette` from `Running`'s `Tunables`. The headless run gained `--tunables`.
- 2026-12-14: M6: the entry state and the headless `--entry` ([entry-screen](entry-screen.md)).
- 2026-12-14: M3: `Pointer` with touch, a simulation time step, `?seed=`, the headless `--drag`; the cursor dot became a ring ([wind](wind.md)).

- 2026-12-14: Kept `data-wasm-opt="z"` after comparing it with `3` on release builds (Apple M3, headless Chrome, frame cap off, 1280×800, three rounds of 10 s each). `z`: 731,708 bytes, 287,252 gzipped, 818–827 fps, 1.22 ms of main thread a frame. `3`: 751,296 bytes, 288,337 gzipped, 808–809 fps, 1.23–1.24 ms. Audio: one late buffer in one `z` run, no gaps. Safari not measured.

- 2026-12-14: Simulation time is summed in `f64` (`Clock` in `renderer.rs`) and handed to the sims and shaders as `f32`, so it can't drift or stall. The `f32` they get is coarse in a long-running page: 8 ms after a day, 62 ms after a week.

- 2026-12-14: M8: the web page has a description, a favicon (an SVG data URI, so there are still no asset files), a `<noscript>` line and the final wording of its messages. Checked in headless Chrome with `navigator.gpu` missing, with `requestAdapter` returning null, and with scripts off. Release build: wasm 752 kB (736 kB and 289 kB gzipped before M8's code), small enough to leave as it is.
- 2026-12-14: M8: a lost device is recovered from on the desktop and reported on the web; a lost surface is made again; a suboptimal surface no longer gets reconfigured while its frame is held; repeated refusals back off.
- 2026-12-14: M8: `--fps` and `--sequence` for video capture.
- 2026-12-14: M8 performance, on the reference MacBook Air (M3). Desktop, headless at 2940×1800: 4.2–5.5 ms a frame over two runs. Web, headless Chrome with the frame cap off at 2940×1384: the GPU finishes about 390–405 frames a second, about 2.5 ms each. No per-output defaults are needed. The desktop window and Safari are not measured. The hour-long desktop soak passed (memory flat at about 48 MB). The hour-long web soak (headless Chrome, 1280×800, stirred and clicked) held 60 fps in every sample with no lost device or exception; JS heap 1.1–1.2 MB, wasm memory 7.5 MB, and Chrome's total memory fell from 866 to 490 MB.
- 2026-12-14: M8 done. The owner checked by hand: the frame rate of the desktop window and of the web page in Chrome and Safari, the desktop's recovery from a lost device, and the look, sound and controls on both outputs against the headless render.
- 2026-12-14: A GitHub Actions workflow deploys the web page to GitHub Pages on each push to `main`. Not yet run on GitHub.

## Gotchas

- `std::time::Instant` panics under wasm; use `web-time`.
- On macOS a hidden window makes `get_current_texture` return `Occluded` at once. Don't redraw in a loop on it; wait for `WindowEvent::Occluded(false)`.
- In headless Chrome, the CDP `Emulation.setDeviceMetricsOverride` `deviceScaleFactor` changes `devicePixelRatio` but not the `ResizeObserver` device-pixel box, so the canvas stays at 1×. To test high-DPI, launch Chrome with `--force-device-scale-factor=2`.
- The ortho depth range is fitted to the scene bounds, so geometry outside them is depth-clipped. Anything drawn at the cursor's ground point must allow for that (the cursor ring uses the line renderer's `OVERLAY` flag).
- wgpu reports a destroyed device only once its queue has emptied, so the queue has to be alive and polled.
- In headless Chrome, CDP `Page.setWebLifecycleState` leaves the page hidden after `active`. To test a return from the background, open and close another tab.

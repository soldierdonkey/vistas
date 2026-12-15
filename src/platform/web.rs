//! Web: the `<canvas id="vistas">` from `index.html`, `spawn_local` for the
//! async GPU setup, `console_log`, and readable panics.
//!
//! Canvas sizing needs no code here: winit watches the canvas's own client
//! size with a `ResizeObserver` (device-pixel content box, or CSS size times
//! `devicePixelRatio` where that's unsupported) and sends `Resized` in
//! physical pixels; configuring the surface then sets the canvas's backing
//! size. Sizing from the canvas, not the window, is what lets the page work
//! inside an iframe (decisions: Q2).

use std::future::Future;

use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::platform::web::{EventLoopExtWebSys, WindowAttributesExtWebSys, WindowExtWebSys};
use winit::window::{Window, WindowAttributes};

use crate::app::App;

/// WebGPU only (decisions: Q1).
pub const BACKENDS: wgpu::Backends = wgpu::Backends::BROWSER_WEBGPU;

const CANVAS_ID: &str = "vistas";
/// Class put on `<body>` to show the "graphics stopped" message.
const LOST_CLASS: &str = "gpu-lost";
/// Class put on `<body>` to swap the canvas for the "WebGPU unavailable" message.
const NO_WEBGPU_CLASS: &str = "no-webgpu";

pub fn run() {
    console_error_panic_hook::set_once();
    console_log::init_with_level(log::Level::Info).ok();
    let event_loop = EventLoop::with_user_event().build().expect("event loop");
    let app = App::new(event_loop.create_proxy());
    event_loop.spawn_app(app);
}

fn document() -> web_sys::Document {
    web_sys::window().and_then(|w| w.document()).expect("document")
}

pub fn window_attributes() -> WindowAttributes {
    let canvas = document()
        .get_element_by_id(CANVAS_ID)
        .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok())
        .expect("index.html has <canvas id=\"vistas\">");
    Window::default_attributes()
        .with_canvas(Some(canvas))
        .with_prevent_default(true)
}

/// `?seed=` in the page's URL, which overrides `Params::seed` (decisions: Q16).
pub fn seed_override() -> Option<u32> {
    let query = web_sys::window()?.location().search().ok()?;
    let seed = super::parse_seed(&query);
    if seed.is_none() && query.contains("seed=") {
        log::warn!("?seed= takes a whole number up to {}", u32::MAX);
    }
    seed
}

/// Run a future on the browser's event loop; it can't block.
pub fn spawn(future: impl Future<Output = ()> + 'static) {
    wasm_bindgen_futures::spawn_local(future);
}

/// Whether the browser can give us a WebGPU adapter at all.
pub async fn check_gpu() -> Result<(), String> {
    if wgpu::util::is_browser_webgpu_supported().await {
        Ok(())
    } else {
        Err("this browser has no usable WebGPU".into())
    }
}

/// No usable GPU: show the message in `index.html` instead of a black canvas.
pub fn gpu_unavailable(_event_loop: &ActiveEventLoop, error: &str) {
    log::error!("cannot start: {error}");
    if let Some(body) = document().body() {
        body.set_class_name(NO_WEBGPU_CLASS);
    }
}

/// The device is gone: say so over the last frame and offer a reload.
/// Returns whether to build the GPU state again, which the page doesn't.
pub fn gpu_lost(_event_loop: &ActiveEventLoop) -> bool {
    if let Some(body) = document().body() {
        body.set_class_name(LOST_CLASS);
    }
    false
}

/// Give the canvas a text alternative: what's drawn in it is invisible to
/// screen readers.
pub fn set_canvas_label(window: &Window, label: &str) {
    if let Some(canvas) = window.canvas()
        && canvas.set_attribute("aria-label", label).is_err()
    {
        log::warn!("could not set the canvas's aria-label");
    }
}

/// Whether the browser asks for less motion.
pub fn reduced_motion() -> bool {
    web_sys::window()
        .and_then(|w| w.match_media("(prefers-reduced-motion: reduce)").ok().flatten())
        .is_some_and(|query| query.matches())
}

/// The browser fills audio buffers from the main thread, so it takes a larger
/// one than the desktop.
pub fn audio_buffer_size(web_frames: u32) -> cpal::BufferSize {
    cpal::BufferSize::Fixed(web_frames.clamp(256, 16_384))
}

/// Call `changed` with whether the tab is shown, each time that changes, for
/// the rest of the page's life.
pub fn on_visibility_change(mut changed: impl FnMut(bool) + 'static) {
    let listener = Closure::<dyn FnMut()>::new(move || changed(!document().hidden()));
    if document()
        .add_event_listener_with_callback("visibilitychange", listener.as_ref().unchecked_ref())
        .is_err()
    {
        log::warn!("could not watch the tab's visibility");
    }
    listener.forget();
}

/// The web build reads no files: it always uses the compiled-in defaults
/// ([tunables](../../docs/features/tunables.md)).
#[derive(Default)]
pub struct TunablesFile;

impl TunablesFile {
    pub fn new() -> Self {
        Self
    }

    pub fn poll(&mut self) -> Option<String> {
        None
    }
}

//! Vistas: wind over the ice lake. One crate for both outputs: the desktop
//! window (`src/main.rs`) and the web page (the wasm entry point below).

pub mod app;
pub mod audio;
pub mod entry;
pub mod gpu;
pub mod input;
pub mod params;
pub mod platform;
pub mod scene;
pub mod sim;

/// Start the scene on whichever output this was built for.
pub fn run() {
    platform::run();
}

/// The wasm entry point, called when the module loads.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    run();
}

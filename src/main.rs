//! Desktop entry point. The web build starts from `start()` in `src/lib.rs`.

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    vistas::run();
}

#[cfg(target_arch = "wasm32")]
fn main() {}

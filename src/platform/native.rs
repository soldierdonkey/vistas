//! Desktop: a native window, `pollster` for the async GPU setup, `env_logger`,
//! the `--headless` flag ([`super::headless`]), and the `tunables.ron` watcher.

use std::future::Future;
use std::path::PathBuf;
use std::time::SystemTime;

use web_time::{Duration, Instant};

use winit::dpi::LogicalSize;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowAttributes};

use crate::app::App;

/// The native backends (Metal on macOS).
pub const BACKENDS: wgpu::Backends = wgpu::Backends::PRIMARY;

pub fn run() {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info,wgpu_core=warn,wgpu_hal=warn,naga=warn"),
    )
    .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    match super::headless::Options::parse(&args) {
        Ok(Some(opts)) => std::process::exit(super::headless::run(&opts)),
        Ok(None) => {}
        Err(e) => {
            eprintln!("{e}\n\n{}", super::headless::USAGE);
            std::process::exit(2);
        }
    }

    let event_loop = EventLoop::with_user_event().build().expect("event loop");
    let mut app = App::new(event_loop.create_proxy());
    event_loop.run_app(&mut app).expect("event loop");
}

pub fn window_attributes() -> WindowAttributes {
    Window::default_attributes()
        .with_title("Vistas: Wind Over the Ice Lake")
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
}

/// Run a future to completion. On the desktop the GPU setup simply blocks.
pub fn spawn(future: impl Future<Output = ()> + 'static) {
    pollster::block_on(future);
}

/// Only the web has a `?seed=`.
pub fn seed_override() -> Option<u32> {
    None
}

/// Native adapters are found by `request_adapter`; nothing to check first.
pub async fn check_gpu() -> Result<(), String> {
    Ok(())
}

/// A window has no text alternative to set.
pub fn set_canvas_label(_window: &Window, _label: &str) {}

/// Only the web is asked for reduced motion.
pub fn reduced_motion() -> bool {
    false
}

/// The desktop uses the device's own buffer.
pub fn audio_buffer_size(_web_frames: u32) -> cpal::BufferSize {
    cpal::BufferSize::Default
}

/// The desktop keeps playing when the window is hidden.
pub fn on_visibility_change(_changed: impl FnMut(bool) + 'static) {}

/// No usable GPU: log it and quit.
pub fn gpu_unavailable(event_loop: &ActiveEventLoop, error: &str) {
    log::error!("cannot start: {error}");
    event_loop.exit();
}

/// The device is gone: build the GPU state again.
pub fn gpu_lost(_event_loop: &ActiveEventLoop) -> bool {
    log::warn!("starting the GPU again");
    true
}

/// How often `TunablesFile` checks the file's modified time.
const TUNABLES_POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Debug builds only: watches `tunables.ron` in the repo root
/// ([tunables](../../docs/features/tunables.md)). Release builds never read it.
pub struct TunablesFile {
    /// `None` in release builds: the watcher does nothing.
    path: Option<PathBuf>,
    interval: Duration,
    /// The modified time last seen; `None` while the file doesn't exist.
    modified: Option<SystemTime>,
    next_check: Instant,
}

impl Default for TunablesFile {
    fn default() -> Self {
        Self::new()
    }
}

impl TunablesFile {
    pub fn new() -> Self {
        let path = cfg!(debug_assertions).then(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tunables.ron"));
        Self::watching(path, TUNABLES_POLL_INTERVAL)
    }

    fn watching(path: Option<PathBuf>, interval: Duration) -> Self {
        Self {
            path,
            interval,
            modified: None,
            // The first poll reads the file if it's there.
            next_check: Instant::now(),
        }
    }

    /// At most about once a second: the file's text if it changed since the
    /// last call, or an empty string if it was deleted (back to the defaults).
    pub fn poll(&mut self) -> Option<String> {
        let path = self.path.as_ref()?;
        let now = Instant::now();
        if now < self.next_check {
            return None;
        }
        self.next_check = now + self.interval;

        let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if modified == self.modified {
            return None;
        }
        let was_there = self.modified.is_some();
        self.modified = modified;
        match modified {
            Some(_) => match std::fs::read_to_string(path) {
                Ok(text) => Some(text),
                Err(e) => {
                    log::warn!("{}: {e}", path.display());
                    None
                }
            },
            None if was_there => Some(String::new()),
            None => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tunables_file_reports_changes_and_deletion() {
        let dir = std::env::temp_dir().join(format!("vistas-tunables-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tunables.ron");
        let _ = std::fs::remove_file(&path);
        let mut file = TunablesFile::watching(Some(path.clone()), Duration::ZERO);

        assert_eq!(file.poll(), None, "no file yet");
        std::fs::write(&path, "(palette: (exposure: 2.0))").unwrap();
        assert_eq!(file.poll().as_deref(), Some("(palette: (exposure: 2.0))"));
        assert_eq!(file.poll(), None, "unchanged");
        // Make sure the modified time moves even on coarse filesystems.
        let later = SystemTime::now() + Duration::from_secs(5);
        std::fs::write(&path, "(palette: (grain: 0.0))").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert_eq!(file.poll().as_deref(), Some("(palette: (grain: 0.0))"));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(file.poll().as_deref(), Some(""), "deleted: back to the defaults");
        assert_eq!(file.poll(), None);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn tunables_file_waits_between_checks() {
        let path = std::env::temp_dir().join("vistas-never-there.ron");
        let mut file = TunablesFile::watching(Some(path), Duration::from_secs(3600));
        assert_eq!(file.poll(), None);
        assert!(file.next_check > Instant::now(), "the next check is an hour away");
    }
}

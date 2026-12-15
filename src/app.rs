//! The app: a winit `ApplicationHandler` that waits for the GPU, shows the
//! entry screen, then runs ([app-shell](../docs/features/app-shell.md)).
//!
//! GPU setup is async on both outputs. `resumed` creates the window and starts
//! the setup through `platform::spawn` (blocking on the desktop, `spawn_local`
//! on the web), and the result comes back as a `UserEvent`. Until then the app
//! is in `State::WaitingForGpu` and draws nothing.

use std::sync::Arc;

use web_time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, MouseButton, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::audio::Audio;
use crate::entry::{self, EntryScreen};
use crate::gpu::context::{Acquired, GpuContext, GpuError};
use crate::gpu::renderer::Renderer;
use crate::input::Pointer;
use crate::params::Tunables;
use crate::platform;

/// How often the frame rate is logged.
const FPS_LOG_INTERVAL: Duration = Duration::from_secs(10);

/// The longest step the simulation takes. After a stall or a hidden window it
/// carries on from where it was instead of leaping.
const MAX_STEP: Duration = Duration::from_millis(50);

/// Frames in a row the surface may refuse before the next try waits
/// `RETRY_DELAY`, so a lasting failure doesn't spin the loop.
const QUICK_RETRIES: u32 = 3;
const RETRY_DELAY: Duration = Duration::from_millis(100);

/// A device lost this many times, each within `RECOVERY_WINDOW` of the one
/// before, is given up on.
const MAX_RECOVERIES: u32 = 3;
const RECOVERY_WINDOW: Duration = Duration::from_secs(60);

pub enum UserEvent {
    GpuReady(Box<Running>),
    GpuFailed(String),
}

enum State {
    WaitingForGpu,
    /// The entry screen is part of this: see `Running::entry`.
    Running(Box<Running>),
    Failed,
}

/// What outlives a lost GPU device.
struct Carried {
    tunables: Tunables,
    tunables_file: platform::TunablesFile,
    entry: Option<EntryScreen>,
    audio: Option<Audio>,
    muted: bool,
}

impl Carried {
    fn new() -> Self {
        let mut tunables = Tunables::default();
        // The web's `?seed=`.
        tunables.params.seed = platform::seed_override().or(tunables.params.seed);
        Self {
            tunables,
            tunables_file: platform::TunablesFile::new(),
            entry: Some(EntryScreen::new(platform::reduced_motion())),
            audio: None,
            muted: false,
        }
    }
}

/// Everything that needs the GPU.
pub struct Running {
    gpu: GpuContext,
    renderer: Renderer,
    tunables: Tunables,
    /// Debug desktop builds: `tunables.ron`, re-read when it changes.
    tunables_file: platform::TunablesFile,
    /// The entry screen, until it has faded out. While it waits, input only
    /// enters and the pointer doesn't reach the scene.
    entry: Option<EntryScreen>,
    /// The sound, from entering on; `None` without a device.
    audio: Option<Audio>,
    /// The M key.
    muted: bool,
    /// When the last frame was drawn.
    last_frame: Instant,
}

impl Running {
    async fn new(window: Arc<Window>, carried: Carried) -> Result<Self, GpuError> {
        let gpu = GpuContext::new(window.clone(), window.inner_size()).await?;
        let size = gpu.size();
        let Carried { tunables, tunables_file, entry, audio, muted } = carried;
        let renderer = Renderer::new(
            &gpu.device,
            &gpu.queue,
            gpu.view_format(),
            size.width,
            size.height,
            &tunables.params,
            crate::sim::wind::random_seed(),
        );
        Ok(Self {
            gpu,
            renderer,
            tunables,
            tunables_file,
            entry,
            audio,
            muted,
            last_frame: Instant::now(),
        })
    }

    /// Apply `tunables.ron` if it changed. A file that doesn't parse is
    /// logged and the last good values stay.
    fn reload_tunables(&mut self) {
        let Some(text) = self.tunables_file.poll() else {
            return;
        };
        match Tunables::from_ron(&text) {
            Ok(tunables) => {
                self.tunables = tunables;
                log::info!("tunables.ron applied");
            }
            Err(e) => log::warn!("tunables.ron: {e}; keeping the last good values"),
        }
    }

    fn log_readback(&mut self) {
        let stats = self.renderer.take_readback_stats();
        if let Some(r) = self.renderer.reading() {
            log::info!(
                "readback: delay {:.1} frames (max {}), {} arrived, {} skipped; feet {:+.2} {:+.2} {:+.2} m, wind {:.1} m/s",
                f64::from(stats.total_delay) / f64::from(stats.arrived.max(1)),
                stats.max_delay,
                stats.arrived,
                stats.skipped,
                r.feet[0],
                r.feet[1],
                r.feet[2],
                r.wind,
            );
        }
    }

    fn awaiting_entry(&self) -> bool {
        self.entry.as_ref().is_some_and(EntryScreen::is_waiting)
    }

    /// Called inside the input event that enters, never later: browsers only
    /// let audio start from a user gesture.
    fn enter(&mut self) {
        log::info!("entering");
        let seed = crate::sim::wind::random_seed();
        self.audio = Audio::start(&self.tunables.params.audio, self.muted, seed);
        if let Some(entry) = &mut self.entry {
            entry.enter();
        }
    }

    fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        if let Some(audio) = &self.audio {
            audio.set_muted(self.muted);
        }
    }

    /// The window is hidden.
    fn hush(&self) {
        if let Some(audio) = &self.audio {
            audio.hush();
        }
    }

    /// Drop what was made with the GPU device and keep the rest.
    fn into_carried(self) -> Carried {
        self.hush();
        Carried {
            tunables: self.tunables,
            tunables_file: self.tunables_file,
            entry: self.entry,
            audio: self.audio,
            muted: self.muted,
        }
    }

    fn resize(&mut self, size: PhysicalSize<u32>) {
        if self.gpu.resize(size) {
            let size = self.gpu.size();
            self.renderer.resize(&self.gpu.device, size.width, size.height);
        }
    }

    fn render(&mut self, window: &Window, pointer: &mut Pointer) -> Drawn {
        self.reload_tunables();
        if self.gpu.is_lost() {
            return Drawn::Lost;
        }
        let (frame, view) = match self.gpu.acquire() {
            Acquired::Frame(frame, view) => (frame, view),
            Acquired::Occluded => return Drawn::Occluded,
            Acquired::Skip => return Drawn::Skipped,
        };
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).min(MAX_STEP);
        self.last_frame = now;
        if pointer.take_jump() {
            self.renderer.reset_stir();
        }
        if let Some(entry) = &mut self.entry {
            entry.update(dt.as_secs_f32());
            if entry.is_done(&self.tunables.palette.entry) {
                self.entry = None;
            }
        }
        let scale_factor = window.scale_factor() as f32;
        let clicks = pointer.take_clicks(&self.tunables.params.stir, scale_factor);
        self.renderer.render(
            &self.gpu.device,
            &self.gpu.queue,
            &view,
            pointer.px,
            &clicks,
            scale_factor,
            dt.as_secs_f32(),
            &self.tunables,
            self.entry.as_ref(),
        );
        // Taken every frame, heard or not, so they don't pile up.
        let strikes = self.renderer.take_strikes();
        if let Some(audio) = &self.audio {
            let wind = self.renderer.reading().map(|r| r.wind);
            audio.update(&self.tunables.params.audio, wind, &strikes, self.renderer.tips());
        }
        window.pre_present_notify();
        self.gpu.present(frame);
        Drawn::Presented
    }
}

/// Whether an input event leaves the entry screen: a left click, a tap, or
/// Enter or Space. A finger enters as it lifts, which is when browsers count
/// a touch as a user gesture.
fn enters(event: &WindowEvent) -> bool {
    match event {
        WindowEvent::MouseInput { state, button, .. } => {
            *state == ElementState::Pressed && *button == MouseButton::Left
        }
        WindowEvent::Touch(touch) => touch.phase == TouchPhase::Ended,
        // Not the synthetic presses winit sends when a window gains focus.
        WindowEvent::KeyboardInput { event, is_synthetic, .. } => {
            !is_synthetic
                && event.state.is_pressed()
                && !event.repeat
                && matches!(
                    event.physical_key,
                    PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space)
                )
        }
        _ => false,
    }
}

enum Drawn {
    Presented,
    Skipped,
    /// The window is hidden. Drawing stops until winit reports it visible
    /// again; otherwise the loop would spin, since the surface refuses frames
    /// without waiting for vsync.
    Occluded,
    /// The GPU device is gone.
    Lost,
}

pub struct App {
    proxy: EventLoopProxy<UserEvent>,
    window: Option<Arc<Window>>,
    state: State,
    /// The mouse cursor or the touching finger.
    pointer: Pointer,
    occluded: bool,
    /// Frames refused since the last one presented.
    skipped: u32,
    /// When to try drawing again, after too many.
    retry_at: Option<Instant>,
    /// Times the device was lost in quick succession, and the last one.
    recoveries: u32,
    recovered_at: Option<Instant>,
    /// Frames presented since `frames_since`, for the fps log.
    frames: u32,
    frames_since: Instant,
}

impl App {
    pub fn new(proxy: EventLoopProxy<UserEvent>) -> Self {
        Self {
            proxy,
            window: None,
            state: State::WaitingForGpu,
            pointer: Pointer::default(),
            occluded: false,
            skipped: 0,
            retry_at: None,
            recoveries: 0,
            recovered_at: None,
            frames: 0,
            frames_since: Instant::now(),
        }
    }

    fn count_frame(&mut self) {
        self.frames += 1;
        let elapsed = self.frames_since.elapsed();
        if elapsed >= FPS_LOG_INTERVAL {
            let fps = self.frames as f64 / elapsed.as_secs_f64();
            if let State::Running(running) = &mut self.state {
                log::info!("{fps:.1} fps, {:.0} s simulated", running.renderer.seconds());
                running.log_readback();
            }
            self.frames = 0;
            self.frames_since = Instant::now();
        }
    }

    /// Set up the GPU for the window; the result comes back as a `UserEvent`.
    fn start_gpu(&self, window: Arc<Window>, carried: Carried) {
        let proxy = self.proxy.clone();
        platform::spawn(async move {
            let event = match Running::new(window, carried).await {
                Ok(running) => UserEvent::GpuReady(Box::new(running)),
                Err(e) => UserEvent::GpuFailed(e.to_string()),
            };
            // Fails only if the event loop is already gone.
            let _ = proxy.send_event(event);
        });
    }

    /// The device is gone. The desktop builds everything again, with the
    /// simulation starting over; the web offers a reload.
    fn lose_gpu(&mut self, event_loop: &ActiveEventLoop) {
        let State::Running(running) = std::mem::replace(&mut self.state, State::Failed) else {
            return;
        };
        if self.recovered_at.is_none_or(|at| at.elapsed() > RECOVERY_WINDOW) {
            self.recoveries = 0;
        }
        self.recoveries += 1;
        self.recovered_at = Some(Instant::now());
        let carried = running.into_carried();
        if !platform::gpu_lost(event_loop) {
            return;
        }
        if self.recoveries > MAX_RECOVERIES {
            log::error!("the GPU keeps being lost; giving up");
            event_loop.exit();
            return;
        }
        if let Some(window) = self.window.clone() {
            self.state = State::WaitingForGpu;
            self.start_gpu(window, carried);
        }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let window = match event_loop.create_window(platform::window_attributes()) {
            Ok(window) => Arc::new(window),
            Err(e) => {
                platform::gpu_unavailable(event_loop, &format!("window: {e}"));
                self.state = State::Failed;
                return;
            }
        };
        self.window = Some(window.clone());
        self.start_gpu(window, Carried::new());
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        match self.retry_at {
            Some(at) if Instant::now() < at => event_loop.set_control_flow(ControlFlow::WaitUntil(at)),
            retry => {
                event_loop.set_control_flow(ControlFlow::Wait);
                if let (Some(_), Some(window)) = (retry, &self.window) {
                    self.retry_at = None;
                    window.request_redraw();
                }
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::GpuReady(mut running) => {
                if let Some(window) = &self.window {
                    // The window may have been resized while the GPU was being set up.
                    running.resize(window.inner_size());
                    window.request_redraw();
                    platform::set_canvas_label(window, entry::DESCRIPTION);
                }
                self.state = State::Running(running);
                self.frames_since = Instant::now();
            }
            UserEvent::GpuFailed(error) => {
                platform::gpu_unavailable(event_loop, &error);
                self.state = State::Failed;
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match &mut self.state {
            State::Running(running) if running.awaiting_entry() => {
                if enters(&event) {
                    running.enter();
                }
            }
            _ => self.pointer.handle(&event),
        }
        match event {
            // Debug builds: F marks the read-back ice height at the tripod's feet.
            WindowEvent::KeyboardInput { event: ref key, .. }
                if cfg!(debug_assertions)
                    && key.state.is_pressed()
                    && !key.repeat
                    && key.physical_key == PhysicalKey::Code(KeyCode::KeyF) =>
            {
                if let State::Running(running) = &mut self.state {
                    running.renderer.foot_markers ^= true;
                }
            }
            // M mutes and unmutes the sound.
            WindowEvent::KeyboardInput { event: ref key, is_synthetic: false, .. }
                if key.state.is_pressed() && !key.repeat && key.physical_key == PhysicalKey::Code(KeyCode::KeyM) =>
            {
                if let State::Running(running) = &mut self.state {
                    running.toggle_mute();
                }
            }
            // Debug builds: L destroys the GPU device, to try the recovery.
            WindowEvent::KeyboardInput { event: ref key, .. }
                if cfg!(debug_assertions)
                    && key.state.is_pressed()
                    && !key.repeat
                    && key.physical_key == PhysicalKey::Code(KeyCode::KeyL) =>
            {
                if let State::Running(running) = &self.state {
                    running.gpu.device.destroy();
                }
            }
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let State::Running(running) = &mut self.state {
                    running.resize(size);
                }
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            WindowEvent::Occluded(occluded) => {
                let resumed = self.occluded && !occluded;
                self.occluded = occluded;
                if let (true, State::Running(running)) = (occluded, &self.state) {
                    running.hush();
                }
                if let (true, Some(window)) = (resumed, &self.window) {
                    // Restart the fps count so hidden time doesn't drag it down.
                    self.frames = 0;
                    self.frames_since = Instant::now();
                    window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                let (State::Running(running), Some(window)) = (&mut self.state, &self.window) else {
                    return;
                };
                match running.render(window, &mut self.pointer) {
                    Drawn::Presented => {
                        self.skipped = 0;
                        window.request_redraw();
                        self.count_frame();
                    }
                    Drawn::Skipped if !self.occluded => {
                        self.skipped = self.skipped.saturating_add(1);
                        if self.skipped <= QUICK_RETRIES {
                            window.request_redraw();
                        } else {
                            self.retry_at = Some(Instant::now() + RETRY_DELAY);
                        }
                    }
                    Drawn::Skipped => {}
                    Drawn::Occluded => {
                        self.occluded = true;
                        running.hush();
                    }
                    Drawn::Lost => self.lose_gpu(event_loop),
                }
            }
            _ => {}
        }
    }
}

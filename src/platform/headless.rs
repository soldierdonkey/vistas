//! Desktop only: the headless run. `vistas-desktop --headless` renders frames
//! offscreen, with no window, and writes the last one to a PNG
//! ([app-shell](../../docs/features/app-shell.md#headless-run)). It draws through the
//! same `Renderer` as the window, so agents and tests can check what the
//! scene looks like without a display.

use std::fmt;
use std::path::{Path, PathBuf};

use glam::Vec2;

use crate::audio;
use crate::entry::EntryScreen;
use crate::gpu::context::{self, GpuError};
use crate::gpu::renderer::Renderer;
use crate::params::Tunables;

/// The format of the offscreen frame: sRGB, like the window's surface view.
const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// Frames are simulated as if at this rate unless `--fps` says otherwise.
const FRAME_RATE: u32 = 60;
/// Of the WAV that goes with `--sequence`.
const SAMPLE_RATE: u32 = 48_000;
/// The wind's seed unless `--tunables` sets one, so renders are repeatable.
const SEED: u32 = 1;

pub const USAGE: &str = "\
usage: vistas-desktop --headless [options]

Renders the scene offscreen, with no window, and writes the last frame to a PNG.

  --size WxH      viewport in logical pixels        (default 1280x800)
  --scale F       device pixel ratio                (default 1)
  --cursor X,Y    cursor in logical pixels          (default: none)
  --drag X,Y      sweep the cursor to X,Y and back, one way a second
  --click X,Y[@N] click there before frame N (default 0); repeatable
  --frames N      frames to simulate before saving  (default 1)
  --fps N         frames per simulated second       (default 60)
  --sequence DIR  save every frame to DIR as frame_00000.png…, and the sound
                  as DIR/audio.wav; --out is not written
  --entry         show the entry screen, not the running scene
  --feet          mark the read-back ice height at the tripod's feet
  --out PATH      PNG to write                      (default target/headless.png)
  --tunables PATH RON file over the defaults, like tunables.ron (default: none)";

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// Logical pixels.
    pub size: (u32, u32),
    pub scale: f32,
    /// Logical pixels from the top-left.
    pub cursor: Option<Vec2>,
    /// The far end of the cursor's sweep from `cursor`, in logical pixels.
    pub drag: Option<Vec2>,
    /// Clicks in logical pixels, each before the frame given.
    pub clicks: Vec<(Vec2, u32)>,
    pub frames: u32,
    pub feet: bool,
    /// Show the entry screen.
    pub entry: bool,
    pub out: PathBuf,
    pub fps: u32,
    /// Save every frame here, with the sound.
    pub sequence: Option<PathBuf>,
    /// A `tunables.ron`-style file applied over the defaults.
    pub tunables: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            size: (1280, 800),
            scale: 1.0,
            cursor: None,
            drag: None,
            clicks: Vec::new(),
            frames: 1,
            feet: false,
            entry: false,
            out: PathBuf::from("target/headless.png"),
            fps: FRAME_RATE,
            sequence: None,
            tunables: None,
        }
    }
}

impl Options {
    /// Parse the command line, without the program name. `Ok(None)` if
    /// `--headless` isn't given.
    pub fn parse(args: &[String]) -> Result<Option<Self>, String> {
        if !args.iter().any(|a| a == "--headless") {
            return Ok(None);
        }
        let mut opts = Self::default();
        let mut it = args.iter();
        while let Some(arg) = it.next() {
            let mut value = || it.next().ok_or_else(|| format!("{arg} needs a value"));
            match arg.as_str() {
                "--headless" => {}
                "--feet" => opts.feet = true,
                "--entry" => opts.entry = true,
                "--size" => opts.size = parse_pair(value()?, 'x').ok_or("--size takes WxH, e.g. 1280x800")?,
                "--scale" => {
                    opts.scale = value()?.parse().ok().filter(|s: &f32| *s > 0.0).ok_or("--scale takes a positive number")?
                }
                "--cursor" => {
                    let (x, y) = parse_pair::<f32>(value()?, ',').ok_or("--cursor takes X,Y, e.g. 640,400")?;
                    opts.cursor = Some(Vec2::new(x, y));
                }
                "--drag" => {
                    let (x, y) = parse_pair::<f32>(value()?, ',').ok_or("--drag takes X,Y, e.g. 900,500")?;
                    opts.drag = Some(Vec2::new(x, y));
                }
                "--click" => {
                    let text = value()?;
                    let (at, frame) = text.split_once('@').unwrap_or((text, "0"));
                    let bad = "--click takes X,Y or X,Y@N, e.g. 640,400@30";
                    let (x, y) = parse_pair::<f32>(at, ',').ok_or(bad)?;
                    opts.clicks.push((Vec2::new(x, y), frame.trim().parse().map_err(|_| bad)?));
                }
                "--frames" => {
                    opts.frames = value()?.parse().ok().filter(|n| *n > 0).ok_or("--frames takes a whole number above 0")?
                }
                "--fps" => {
                    opts.fps = value()?.parse().ok().filter(|n| (20..=240).contains(n)).ok_or("--fps takes 20 to 240")?
                }
                "--sequence" => opts.sequence = Some(PathBuf::from(value()?)),
                "--out" => opts.out = PathBuf::from(value()?),
                "--tunables" => opts.tunables = Some(PathBuf::from(value()?)),
                other => return Err(format!("unknown option {other}")),
            }
        }
        if opts.size.0 == 0 || opts.size.1 == 0 {
            return Err("--size must be at least 1x1".into());
        }
        Ok(Some(opts))
    }

    /// The frame's size in physical pixels.
    pub fn physical_size(&self) -> (u32, u32) {
        let px = |logical: u32| ((logical as f32 * self.scale).round() as u32).max(1);
        (px(self.size.0), px(self.size.1))
    }
}

fn parse_pair<T: std::str::FromStr>(s: &str, sep: char) -> Option<(T, T)> {
    let (a, b) = s.split_once(sep)?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// A rendered frame: tightly packed sRGB RGBA8 rows, top row first.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        self.rgba[i..i + 4].try_into().unwrap()
    }

    pub fn save_png(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder
            .write_header()
            .and_then(|mut w| w.write_image_data(&self.rgba))
            .map_err(|e| format!("{}: {e}", path.display()))
    }
}

#[derive(Debug)]
pub enum HeadlessError {
    Gpu(GpuError),
    Readback(String),
    Tunables(String),
    Write(String),
}

impl fmt::Display for HeadlessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gpu(e) => e.fmt(f),
            Self::Readback(e) => write!(f, "readback: {e}"),
            Self::Tunables(e) => write!(f, "tunables: {e}"),
            Self::Write(e) => write!(f, "write: {e}"),
        }
    }
}

/// 16-bit stereo PCM at `SAMPLE_RATE`.
fn wav(samples: &[[f32; 2]]) -> Vec<u8> {
    const BLOCK: u32 = 4;
    let data = samples.len() as u32 * BLOCK;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    // PCM, two channels.
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * BLOCK).to_le_bytes());
    out.extend_from_slice(&(BLOCK as u16).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for sample in samples.iter().flatten() {
        out.extend_from_slice(&((sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16).to_le_bytes());
    }
    out
}

fn save_wav(path: &Path, samples: &[[f32; 2]]) -> Result<(), String> {
    std::fs::write(path, wav(samples)).map_err(|e| format!("{}: {e}", path.display()))
}

fn output_texture(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("headless output"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: OUTPUT_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

/// Render `opts.frames` frames offscreen and return the last one.
pub fn render(opts: &Options) -> Result<Image, HeadlessError> {
    pollster::block_on(render_async(opts))
}

async fn render_async(opts: &Options) -> Result<Image, HeadlessError> {
    let instance = context::new_instance(super::BACKENDS);
    let (_adapter, device, queue) = context::request_device(&instance, None).await.map_err(HeadlessError::Gpu)?;

    let (width, height) = opts.physical_size();
    let output = output_texture(&device, width, height);
    let view = output.create_view(&Default::default());

    // The compiled-in defaults unless `--tunables` is given: never
    // `tunables.ron` on its own, so renders and tests are repeatable.
    let tunables = match &opts.tunables {
        Some(path) => std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| Tunables::from_ron(&text))
            .map_err(|e| HeadlessError::Tunables(format!("{}: {e}", path.display())))?,
        None => Tunables::default(),
    };
    let mut renderer = Renderer::new(&device, &queue, OUTPUT_FORMAT, width, height, &tunables.params, SEED);
    renderer.foot_markers = opts.feet;
    let mut entry = opts.entry.then(|| EntryScreen::new(false));
    let mut sound = opts
        .sequence
        .is_some()
        .then(|| (audio::Offline::new(SAMPLE_RATE, &tunables.params.audio, SEED), Vec::new()));
    let dt = 1.0 / opts.fps as f32;
    for frame in 0..opts.frames {
        if let Some(entry) = &mut entry {
            entry.update(dt);
        }
        // There and back every two seconds.
        let sweep = 1.0 - (frame as f32 * dt % 2.0 - 1.0).abs();
        let cursor_px = opts.cursor.map(|c| c.lerp(opts.drag.unwrap_or(c), sweep) * opts.scale);
        // As in the window, the cursor doesn't reach the scene behind the entry screen.
        let cursor_px = cursor_px.filter(|_| entry.is_none());
        let clicks_px: Vec<Vec2> = opts
            .clicks
            .iter()
            .filter(|&&(_, at)| at == frame && entry.is_none())
            .map(|&(c, _)| c * opts.scale)
            .collect();
        renderer.render(&device, &queue, &view, cursor_px, &clicks_px, opts.scale, dt, &tunables, entry.as_ref());
        let strikes = renderer.take_strikes();
        // Keep the GPU in step, as vsync does in a window; otherwise frames
        // pile up and the readback arrives a hundred of them late.
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| HeadlessError::Readback(e.to_string()))?;
        if let (Some(dir), Some((sound, samples))) = (&opts.sequence, &mut sound) {
            read_back(&device, &queue, &output)?
                .save_png(&dir.join(format!("frame_{frame:05}.png")))
                .map_err(HeadlessError::Write)?;
            // Counted from the start, so rounding can't pull it off the picture.
            let upto = (u64::from(frame) + 1) * u64::from(SAMPLE_RATE) / u64::from(opts.fps);
            let count = upto as usize - samples.len();
            let wind = renderer.reading().map(|r| r.wind);
            sound.render(&tunables.params.audio, wind, &strikes, renderer.tips(), count, samples);
        }
    }
    if let (Some(dir), Some((_, samples))) = (&opts.sequence, &sound) {
        save_wav(&dir.join("audio.wav"), samples).map_err(HeadlessError::Write)?;
    }

    if let Some(r) = renderer.reading() {
        log::info!("readback: {r:?}; {:?}", renderer.take_readback_stats());
    }

    read_back(&device, &queue, &output)
}

/// An RGBA8 texture's pixels, copied back to the CPU.
fn read_back(device: &wgpu::Device, queue: &wgpu::Queue, output: &wgpu::Texture) -> Result<Image, HeadlessError> {
    let (width, height) = (output.width(), output.height());
    // Rows in a texture-to-buffer copy are padded to 256 bytes.
    let row = width * 4;
    let padded_row = row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("headless readback"),
        size: u64::from(padded_row) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        output.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_row),
                rows_per_image: Some(height),
            },
        },
        output.size(),
    );
    queue.submit([encoder.finish()]);

    let (tx, rx) = std::sync::mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |result| {
        let _ = tx.send(result);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| HeadlessError::Readback(e.to_string()))?;
    rx.recv()
        .map_err(|e| HeadlessError::Readback(e.to_string()))?
        .map_err(|e| HeadlessError::Readback(e.to_string()))?;

    let mapped = buffer
        .get_mapped_range(..)
        .map_err(|e| HeadlessError::Readback(e.to_string()))?;
    let mut rgba = Vec::with_capacity((row * height) as usize);
    for line in mapped.chunks_exact(padded_row as usize) {
        rgba.extend_from_slice(&line[..row as usize]);
    }
    Ok(Image { width, height, rgba })
}

/// `--headless`: render, save, and return the process exit code.
pub fn run(opts: &Options) -> i32 {
    let started = web_time::Instant::now();
    match render(opts).map_err(|e| e.to_string()).and_then(|image| {
        if opts.sequence.is_none() {
            image.save_png(&opts.out)?;
        }
        Ok(image)
    }) {
        Ok(image) => {
            log::info!(
                "wrote {} ({}×{} px, {} frame(s), {:.0} ms)",
                opts.sequence.as_ref().unwrap_or(&opts.out).display(),
                image.width,
                image.height,
                opts.frames,
                started.elapsed().as_secs_f64() * 1000.0
            );
            0
        }
        Err(e) => {
            log::error!("headless run failed: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Scene;
    use crate::scene::camera::Camera;
    use glam::{Vec3, Vec3Swizzles};

    /// Resized away and back with no frame drawn in between, the targets are
    /// new ones at the old size, and the later passes have to follow.
    #[test]
    fn the_picture_still_moves_after_resizing_away_and_back() {
        let instance = context::new_instance(crate::platform::BACKENDS);
        let (_adapter, device, queue) = match pollster::block_on(context::request_device(&instance, None)) {
            Ok(gpu) => gpu,
            Err(GpuError::NoAdapter(e)) => {
                eprintln!("skipping: no GPU adapter ({e})");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let (width, height) = (320, 200);
        let output = output_texture(&device, width, height);
        let view = output.create_view(&Default::default());
        // Without grain, only the scene can change the picture.
        let mut tunables = Tunables::default();
        tunables.palette.grain = 0.0;
        let mut renderer = Renderer::new(&device, &queue, OUTPUT_FORMAT, width, height, &tunables.params, SEED);
        let run = |renderer: &mut Renderer| {
            for _ in 0..30 {
                renderer.render(&device, &queue, &view, None, &[], 1.0, 1.0 / 60.0, &tunables, None);
                device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            }
            read_back(&device, &queue, &output).expect("readback").rgba
        };
        run(&mut renderer);
        renderer.resize(&device, width / 2, height / 2);
        renderer.resize(&device, width, height);
        let before = run(&mut renderer);
        let after = run(&mut renderer);
        assert!(before != after, "the picture froze");
    }

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn parses_flags() {
        assert_eq!(Options::parse(&args("")).unwrap(), None);
        let o = Options::parse(&args(
            "--headless --size 640x400 --scale 2 --cursor 10,20.5 --frames 3 --out x.png --tunables t.ron --entry \
             --click 1,2 --click 3,4@5",
        ))
        .unwrap()
        .unwrap();
        assert_eq!(o.size, (640, 400));
        assert_eq!(o.scale, 2.0);
        assert_eq!(o.cursor, Some(Vec2::new(10.0, 20.5)));
        assert_eq!(o.frames, 3);
        assert_eq!(o.out, PathBuf::from("x.png"));
        assert_eq!(o.tunables, Some(PathBuf::from("t.ron")));
        assert!(o.entry);
        assert_eq!(o.clicks, vec![(Vec2::new(1.0, 2.0), 0), (Vec2::new(3.0, 4.0), 5)]);
        assert_eq!(o.physical_size(), (1280, 800));
        assert!(Options::parse(&args("--headless --click 1,2@x")).is_err());
        assert!(Options::parse(&args("--headless --size 640")).is_err());
        assert!(Options::parse(&args("--headless --frames")).is_err());
        assert!(Options::parse(&args("--headless --bogus")).is_err());
        let o = Options::parse(&args("--headless --fps 30 --sequence out")).unwrap().unwrap();
        assert_eq!((o.fps, o.sequence), (30, Some(PathBuf::from("out"))));
        assert!(Options::parse(&args("--headless --fps 0")).is_err());
    }

    #[test]
    fn the_wav_header_counts_its_samples() {
        let bytes = wav(&[[0.0, 1.0], [-1.0, 0.5]]);
        assert_eq!(bytes.len(), 44 + 8);
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 8);
        assert_eq!(i16::from_le_bytes(bytes[46..48].try_into().unwrap()), i16::MAX);
    }

    /// Render, or `None` (and say so) when this machine has no GPU adapter.
    fn render_or_skip(opts: &Options) -> Option<Image> {
        match render(opts) {
            Ok(image) => Some(image),
            Err(HeadlessError::Gpu(GpuError::NoAdapter(e))) => {
                eprintln!("skipping: no GPU adapter ({e})");
                None
            }
            Err(e) => panic!("{e}"),
        }
    }

    /// The brightest red channel within a pixel or two of `at`.
    fn lit(image: &Image, at: Vec2) -> u8 {
        let mut best = 0;
        for dy in -2..=2 {
            for dx in -2..=2 {
                best = best.max(image.pixel((at.x as i32 + dx) as u32, (at.y as i32 + dy) as u32)[0]);
            }
        }
        best
    }

    /// Two points of the cursor ring on screen, and its centre.
    fn ring_points(opts: &Options) -> (Vec2, [Vec2; 2]) {
        let tunables = Tunables::default();
        let (w, h) = opts.physical_size();
        let scene = Scene::build(&tunables.params.layout);
        let camera = Camera::new(scene.bounds, Vec2::new(w as f32, h as f32));
        let ground = &scene.ground;
        let height = |p: Vec2| ground.height(p);
        let cursor = opts.cursor.unwrap() * opts.scale;
        let centre = camera.unproject_to_surface(cursor, ground.top(), height).unwrap();
        let radius = tunables.params.stir.radius;
        let draped = |p: Vec3| Vec3::new(p.x, height(p.xz()), p.z);
        (cursor, [centre + Vec3::X * radius, centre - Vec3::X * radius].map(|p| camera.project(draped(p))))
    }

    /// The share of the text's strokes that are bright in every channel.
    fn text_lit(image: &Image, opts: &Options) -> f32 {
        let size = Vec2::new(opts.size.0 as f32, opts.size.1 as f32);
        let mut segments = Vec::new();
        EntryScreen::new(false).draw(size, &Tunables::default().palette.entry, &mut segments);
        let lit = segments
            .iter()
            .filter(|s| {
                let mid = (Vec2::new(s.a[0], s.a[1]) + Vec2::new(s.b[0], s.b[1])) * 0.5 * opts.scale;
                image.pixel(mid.x as u32, mid.y as u32)[..3].iter().all(|&c| c > 150)
            })
            .count();
        lit as f32 / segments.len() as f32
    }

    #[test]
    fn the_entry_screen_shows_text_in_the_centre() {
        for scale in [1.0, 2.0] {
            let mut opts = Options {
                size: (640, 400),
                scale,
                entry: true,
                ..Default::default()
            };
            let Some(entry) = render_or_skip(&opts) else { return };
            opts.entry = false;
            let running = render_or_skip(&opts).unwrap();
            let (entry, running) = (text_lit(&entry, &opts), text_lit(&running, &opts));
            assert!(entry > 0.9, "scale {scale}: no text: {entry}");
            assert!(running < 0.3, "scale {scale}: lit in the running scene: {running}");
        }
    }

    #[test]
    fn cursor_ring_surrounds_the_cursor() {
        for scale in [1.0, 2.0] {
            // The top-left corner: black, past the edge of the scene's ground.
            let mut opts = Options {
                size: (640, 400),
                scale,
                cursor: Some(Vec2::new(40.0, 30.0)),
                ..Default::default()
            };
            let (centre, points) = ring_points(&opts);
            let Some(image) = render_or_skip(&opts) else { return };
            assert_eq!((image.width, image.height), opts.physical_size());
            opts.cursor = None;
            let empty = render_or_skip(&opts).unwrap();
            for p in points {
                assert!(lit(&empty, p) < 40, "scale {scale}: lit with no cursor at {p}");
                assert!(lit(&image, p) > 60, "scale {scale}: no ring at {p}: {}", lit(&image, p));
            }
            assert!(lit(&image, centre) < 40, "scale {scale}: the ring's middle is empty");
        }
    }

    #[test]
    fn cursor_ring_shows_over_ground_outside_the_scene() {
        // Below the scene in a tall viewport: past the ground's border and
        // outside the depth range fitted to the scene bounds.
        let opts = Options {
            size: (300, 900),
            cursor: Some(Vec2::new(150.0, 850.0)),
            ..Default::default()
        };
        let Some(image) = render_or_skip(&opts) else { return };
        let (_, points) = ring_points(&opts);
        assert!(lit(&image, points[0]) > 40, "no ring: {}", lit(&image, points[0]));
    }
}

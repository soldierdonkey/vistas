//! The click-to-start screen ([entry-screen](../../docs/features/entry-screen.md)):
//! its state, the fade out of it, and the text laid out as screen-space lines.

pub mod stroke_font;

use std::f32::consts::TAU;

use glam::{Vec2, Vec3};

use crate::gpu::lines::{self, Material, Segment};
use crate::params::Entry;
use stroke_font::{CAP_HEIGHT, glyph};

/// The description on the entry screen.
pub const DESCRIPTION: &str = "The Pond in Winter";
/// The line below it, on every device.
pub const PROMPT: &str = "enter the experience";

/// The entry screen, from its first frame until the fade out of it has ended.
#[derive(Debug, Default)]
pub struct EntryScreen {
    /// Seconds shown, for the prompt's pulse.
    time: f32,
    /// Seconds since entering; `None` while waiting.
    entered: Option<f32>,
    /// No zoom-in on entering: the viewer asked for reduced motion.
    still: bool,
}

/// Smoothstep of `t / duration`, from 0 to 1. A duration of 0 is instant.
fn ease(t: f32, duration: f32) -> f32 {
    let x = if duration > 0.0 { (t / duration).clamp(0.0, 1.0) } else { 1.0 };
    x * x * (3.0 - 2.0 * x)
}

impl EntryScreen {
    pub fn new(reduced_motion: bool) -> Self {
        Self {
            still: reduced_motion,
            ..Self::default()
        }
    }

    /// Whether input should enter, not reach the scene.
    pub fn is_waiting(&self) -> bool {
        self.entered.is_none()
    }

    /// Start the fade into the scene.
    pub fn enter(&mut self) {
        self.entered.get_or_insert(0.0);
    }

    pub fn update(&mut self, dt: f32) {
        self.time += dt;
        if let Some(t) = &mut self.entered {
            *t += dt;
        }
    }

    /// Whether nothing of the entry screen is left to draw.
    pub fn is_done(&self, look: &Entry) -> bool {
        let zoom_time = if self.zooms(look) { look.zoom_time } else { 0.0 };
        self.entered.is_some_and(|t| t >= look.fade_time.max(zoom_time))
    }

    /// How far the fade has gone, 0–1.
    fn faded(&self, look: &Entry) -> f32 {
        self.entered.map_or(0.0, |t| ease(t, look.fade_time))
    }

    /// The scene's brightness, from `Entry::dim` up to 1.
    pub fn scene_brightness(&self, look: &Entry) -> f32 {
        let dim = look.dim.clamp(0.0, 1.0);
        dim + (1.0 - dim) * self.faded(look)
    }

    fn zooms(&self, look: &Entry) -> bool {
        !self.still && look.zoom > 1.0
    }

    /// The camera's zoom: closer on the entry screen, easing to 1, the locked view.
    pub fn zoom(&self, look: &Entry) -> f32 {
        if !self.zooms(look) {
            return 1.0;
        }
        let out = self.entered.map_or(0.0, |t| ease(t, look.zoom_time));
        look.zoom + (1.0 - look.zoom) * out
    }

    /// Add the text to `out`, for a viewport of `size` logical pixels.
    pub fn draw(&self, size: Vec2, look: &Entry, out: &mut Vec<Segment>) {
        let alpha = 1.0 - self.faded(look);
        if alpha <= 0.0 {
            return;
        }
        let phase = self.time / look.pulse_period.max(0.1);
        let pulse = 1.0 - look.pulse_depth * (0.5 - 0.5 * (phase * TAU).cos());
        let text = layout(&[DESCRIPTION, PROMPT], size, look);
        for line in &text.lines {
            let intensity = alpha * if line.paragraph == 1 { pulse } else { 1.0 };
            line.draw(text.cap_height, intensity, out);
        }
    }
}

/// One wrapped line of text, placed on the screen.
#[derive(Debug, PartialEq)]
struct Line {
    text: String,
    /// Which paragraph it came from.
    paragraph: usize,
    /// The pen's start on the baseline, in logical pixels from the top-left.
    at: Vec2,
}

impl Line {
    fn draw(&self, cap_height: f32, intensity: f32, out: &mut Vec<Segment>) {
        let scale = cap_height / CAP_HEIGHT;
        let mut pen = self.at;
        for g in self.text.chars().map(glyph) {
            for stroke in g.strokes {
                for pair in stroke.windows(2) {
                    let [a, b] = [pair[0], pair[1]].map(|(x, y)| {
                        let p = pen + Vec2::new(f32::from(x), f32::from(y)) * scale;
                        Vec3::new(p.x, p.y, 0.0)
                    });
                    let mut segment = Segment::new(a, b, Material::Text).with_flags(lines::SCREEN);
                    segment.intensity = intensity;
                    out.push(segment);
                }
            }
            pen.x += f32::from(g.advance) * scale;
        }
    }
}

struct Layout {
    cap_height: f32,
    lines: Vec<Line>,
}

/// Width of `text` in font units.
fn width(text: &str) -> f32 {
    text.chars().map(|c| f32::from(glyph(c).advance)).sum()
}

/// Break `text` into lines of at most `max` font units, at spaces, and within
/// a word only if the word alone is too long.
fn wrap(text: &str, max: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() {
            if width(&line) + width(" ") + width(word) <= max {
                line.push(' ');
                line.push_str(word);
                continue;
            }
            lines.push(std::mem::take(&mut line));
        }
        for c in word.chars() {
            if !line.is_empty() && width(&line) + f32::from(glyph(c).advance) > max {
                lines.push(std::mem::take(&mut line));
            }
            line.push(c);
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// The cap height of the text in a viewport of `size` logical pixels.
fn cap_height(size: Vec2, look: &Entry) -> f32 {
    let fit = (size / Vec2::from(look.reference_size).max(Vec2::ONE)).min_element();
    let [lo, hi] = look.scale_range;
    look.size * fit.clamp(lo, hi.max(lo))
}

/// Wrap each paragraph, centre every line, and centre the block, a blank line
/// between paragraphs. The text shrinks if the block is taller than the view.
fn layout(paragraphs: &[&str], size: Vec2, look: &Entry) -> Layout {
    let mut cap = cap_height(size, look);
    loop {
        let scale = cap / CAP_HEIGHT;
        // `max_width` is given at the unscaled text size.
        let max = (look.max_width * cap / look.size.max(1.0)).min(size.x * look.width_share);
        let step = cap * look.line_height;
        let mut lines = Vec::new();
        // Rows from the first baseline.
        let mut row = 0.0;
        for (paragraph, text) in paragraphs.iter().enumerate() {
            if paragraph > 0 {
                row += 1.0;
            }
            for text in wrap(text, max / scale) {
                let x = (size.x - width(&text) * scale) * 0.5;
                lines.push(Line {
                    text,
                    paragraph,
                    at: Vec2::new(x, row * step),
                });
                row += 1.0;
            }
        }
        // From the first line's cap top to the last line's baseline.
        let height = (row - 1.0).max(0.0) * step + cap;
        if height > size.y * look.width_share && cap > 4.0 {
            cap *= 0.9;
            continue;
        }
        let top = (size.y - height) * 0.5;
        for line in &mut lines {
            line.at.y += top + cap;
        }
        return Layout { cap_height: cap, lines };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: &str = "Wind blows across a frozen lake. A surveyor's level stands on the ice and shines its \
                        beam at a staff on the far shore, and never quite holds still.";

    #[test]
    fn wrapping_keeps_every_word_within_the_width() {
        let max = width("Wind blows across a frozen");
        let lines = wrap(LONG, max);
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|l| width(l) <= max), "{lines:?}");
        assert_eq!(lines.join(" "), LONG.split_whitespace().collect::<Vec<_>>().join(" "));
        // Greedy: the next word wouldn't have fitted.
        for pair in lines.windows(2) {
            let next = pair[1].split(' ').next().unwrap();
            assert!(width(&pair[0]) + width(" ") + width(next) > max, "{pair:?}");
        }
    }

    #[test]
    fn a_word_wider_than_the_line_is_split() {
        let max = width("mmm");
        let lines = wrap("a mmmmmmm", max);
        assert_eq!(lines, ["a", "mmm", "mmm", "m"]);
        assert_eq!(wrap("  ", max), Vec::<String>::new());
    }

    #[test]
    fn lines_and_block_are_centred_and_fit_the_view() {
        let look = Entry::default();
        for size in [
            Vec2::new(1280.0, 800.0),
            Vec2::new(390.0, 844.0),
            Vec2::new(3440.0, 1440.0),
            Vec2::new(844.0, 390.0),
            Vec2::new(320.0, 240.0),
        ] {
            let text = layout(&[LONG, PROMPT], size, &look);
            let scale = text.cap_height / CAP_HEIGHT;
            for line in &text.lines {
                let w = width(&line.text) * scale;
                assert!((line.at.x + w * 0.5 - size.x * 0.5).abs() < 1e-2, "{size}: off centre");
                assert!(line.at.x >= 0.0, "{size}: too wide");
            }
            let top = text.lines[0].at.y - text.cap_height;
            let bottom = text.lines.last().unwrap().at.y;
            assert!((top + bottom - size.y).abs() < 1e-2, "{size}: {top}..{bottom}");
            assert!(top >= 0.0, "{size}: too tall");
        }
    }

    #[test]
    fn the_text_grows_with_the_view_within_limits() {
        let look = Entry::default();
        let cap = |w, h| cap_height(Vec2::new(w, h), &look);
        assert_eq!(cap(390.0, 844.0), look.size * look.scale_range[0]);
        assert!(cap(1280.0, 800.0) > cap(390.0, 844.0));
        assert_eq!(cap(5000.0, 3000.0), look.size * look.scale_range[1]);
    }

    #[test]
    fn entering_fades_the_text_out_and_the_scene_in() {
        let look = Entry::default();
        let size = Vec2::new(1280.0, 800.0);
        let mut screen = EntryScreen::new(false);
        screen.update(3.0);
        assert!(screen.is_waiting() && !screen.is_done(&look));
        assert_eq!(screen.scene_brightness(&look), look.dim);
        assert_eq!(screen.zoom(&look), look.zoom);

        screen.enter();
        screen.update(look.fade_time * 0.5);
        // A second click changes nothing.
        screen.enter();
        assert!(!screen.is_waiting());
        let mid = screen.scene_brightness(&look);
        assert!(mid > look.dim && mid < 1.0, "{mid}");

        screen.update(look.fade_time.max(look.zoom_time));
        assert!(screen.is_done(&look));
        assert_eq!(screen.scene_brightness(&look), 1.0);
        assert_eq!(screen.zoom(&look), 1.0);
        let mut segments = Vec::new();
        screen.draw(size, &look, &mut segments);
        assert!(segments.is_empty());
    }

    #[test]
    fn reduced_motion_keeps_the_camera_still() {
        let look = Entry::default();
        let mut screen = EntryScreen::new(true);
        assert_eq!(screen.zoom(&look), 1.0);
        screen.enter();
        screen.update(look.fade_time);
        assert!(screen.is_done(&look));
    }
}

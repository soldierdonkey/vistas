//! Cursor and touch input ([wind](../docs/features/wind.md#cursor-control-stirring)):
//! where the pointer is, how its movement over the ground stirs the wind, and
//! its clicks and taps, which crack the ice ([ice](../docs/features/ice.md#cracks)).

use glam::Vec2;
use web_time::Instant;
use winit::event::{ElementState, MouseButton, TouchPhase, WindowEvent};

use crate::params::Stir;
use crate::sim::wind::{IMPULSE_SLOTS, ImpulseRing};

/// A finger that went down, for telling a tap from a drag.
#[derive(Debug)]
struct Down {
    at: Instant,
    /// Where it landed, in physical pixels.
    from: Vec2,
    /// The furthest it has moved from there, in physical pixels.
    moved: f32,
}

/// A press or a tap not yet taken: where, in physical pixels, and for a tap
/// how far the finger moved (physical pixels) and how long it was down (s).
#[derive(Debug)]
struct Click {
    at: Vec2,
    tap: Option<(f32, f32)>,
}

/// The mouse cursor or the first finger, in physical pixels from the window's
/// top-left, and its clicks.
#[derive(Debug, Default)]
pub struct Pointer {
    pub px: Option<Vec2>,
    finger: Option<u64>,
    down: Option<Down>,
    jumped: bool,
    clicks: Vec<Click>,
}

impl Pointer {
    pub fn handle(&mut self, event: &WindowEvent) {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.px = Some(Vec2::new(position.x as f32, position.y as f32));
            }
            WindowEvent::CursorLeft { .. } => self.px = None,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => self.press(),
            WindowEvent::Touch(touch) => {
                let at = Vec2::new(touch.location.x as f32, touch.location.y as f32);
                self.touch(touch.phase, touch.id, at, Instant::now());
            }
            _ => {}
        }
    }

    /// A left mouse button press, where the cursor is.
    fn press(&mut self) {
        if let Some(at) = self.px {
            self.clicks.push(Click { at, tap: None });
        }
    }

    fn touch(&mut self, phase: TouchPhase, id: u64, at: Vec2, now: Instant) {
        if phase == TouchPhase::Started && self.finger.is_none() {
            self.finger = Some(id);
            self.px = Some(at);
            self.down = Some(Down { at: now, from: at, moved: 0.0 });
            self.jumped = true;
        } else if self.finger == Some(id) {
            if let Some(down) = &mut self.down {
                down.moved = down.moved.max(at.distance(down.from));
            }
            if phase == TouchPhase::Moved {
                self.px = Some(at);
            } else {
                let down = self.down.take();
                // A lift is a tap if it was short and still; a cancel never is.
                if let (TouchPhase::Ended, Some(down)) = (phase, down) {
                    let held = now.saturating_duration_since(down.at).as_secs_f32();
                    self.clicks.push(Click { at, tap: Some((down.moved, held)) });
                }
                self.finger = None;
                self.px = None;
                self.jumped = true;
            }
        }
    }

    /// The presses and taps since the last call, in physical pixels. A touch
    /// counts if it moved under `stir.tap_slop` logical pixels and was down
    /// under `stir.tap_time`; anything longer or wider only stirred.
    pub fn take_clicks(&mut self, stir: &Stir, scale_factor: f32) -> Vec<Vec2> {
        let slop = stir.tap_slop.max(0.0) * scale_factor;
        self.clicks
            .drain(..)
            .filter(|c| c.tap.is_none_or(|(moved, held)| moved <= slop && held <= stir.tap_time))
            .map(|c| c.at)
            .collect()
    }

    /// Whether a finger landed or lifted since the last call: the position
    /// jumped rather than moved.
    pub fn take_jump(&mut self) -> bool {
        std::mem::take(&mut self.jumped)
    }
}

/// The added wind speed at an impulse's centre for a pointer moving at `speed` m/s.
pub fn push_strength(speed: f32, stir: &Stir) -> f32 {
    stir.strength * (speed / stir.full_speed.max(0.1)).clamp(0.0, 1.0)
}

/// Turns the pointer's path over the ground into impulses, one per
/// `Stir::spacing` metres travelled. A still pointer emits none.
#[derive(Debug, Default)]
pub struct Stirrer {
    /// Where the pointer was on the ground (world X, Z) last frame.
    last: Option<Vec2>,
    /// Smoothed, m/s.
    velocity: Vec2,
    /// Metres since the last impulse.
    travelled: f32,
}

impl Stirrer {
    /// Forget the path, so a jump in the pointer's position isn't a movement.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn update(&mut self, at: Option<Vec2>, dt: f32, time: f32, stir: &Stir, ring: &mut ImpulseRing) {
        let Some(at) = at else {
            self.reset();
            return;
        };
        let Some(last) = self.last.replace(at) else {
            return;
        };
        if dt <= 0.0 {
            return;
        }
        let delta = at - last;
        let blend = 1.0 - (-dt / stir.smoothing.max(1e-3)).exp();
        self.velocity = self.velocity.lerp(delta / dt, blend);

        let length = delta.length();
        let spacing = stir.spacing.max(0.1);
        let push = self.velocity.normalize_or_zero() * push_strength(self.velocity.length(), stir);
        let mut next = spacing - self.travelled;
        // A teleport needn't fill the ring more than once.
        for _ in 0..IMPULSE_SLOTS {
            if next > length {
                break;
            }
            ring.push(last + delta * (next / length), push, time);
            next += spacing;
        }
        self.travelled = (self.travelled + length) % spacing;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pushes(ring: &ImpulseRing) -> Vec<Vec2> {
        ring.slots()
            .iter()
            .map(|s| Vec2::new(s.at_push.z, s.at_push.w))
            .filter(|p| *p != Vec2::ZERO)
            .collect()
    }

    #[test]
    fn strength_grows_with_speed_up_to_the_full_speed() {
        let stir = Stir::default();
        assert_eq!(push_strength(0.0, &stir), 0.0);
        assert!((push_strength(stir.full_speed * 0.5, &stir) - stir.strength * 0.5).abs() < 1e-5);
        assert_eq!(push_strength(stir.full_speed, &stir), stir.strength);
        assert_eq!(push_strength(stir.full_speed * 10.0, &stir), stir.strength);
    }

    #[test]
    fn impulses_follow_the_distance_travelled() {
        let stir = Stir::default();
        let (mut stirrer, mut ring) = (Stirrer::default(), ImpulseRing::default());
        // Ten spacings along +X, in small steps.
        for i in 0..=100 {
            let at = Vec2::new(i as f32 * stir.spacing * 0.1, 0.0);
            stirrer.update(Some(at), 1.0 / 60.0, i as f32 / 60.0, &stir, &mut ring);
        }
        let pushes = pushes(&ring);
        assert!((9..=10).contains(&pushes.len()), "{}", pushes.len());
        assert!(pushes.iter().all(|p| p.x > 0.0 && p.y.abs() < 1e-5));
    }

    #[test]
    fn a_still_or_jumping_pointer_emits_nothing() {
        let stir = Stir::default();
        let (mut stirrer, mut ring) = (Stirrer::default(), ImpulseRing::default());
        for _ in 0..100 {
            stirrer.update(Some(Vec2::ONE), 1.0 / 60.0, 0.0, &stir, &mut ring);
        }
        // Off the window and back somewhere else.
        stirrer.update(None, 1.0 / 60.0, 0.0, &stir, &mut ring);
        stirrer.update(Some(Vec2::splat(40.0)), 1.0 / 60.0, 0.0, &stir, &mut ring);
        assert!(pushes(&ring).is_empty());
    }

    #[test]
    fn a_second_finger_is_ignored_and_lifting_clears() {
        let mut p = Pointer::default();
        let now = Instant::now();
        p.touch(TouchPhase::Started, 1, Vec2::ONE, now);
        p.touch(TouchPhase::Started, 2, Vec2::splat(9.0), now);
        p.touch(TouchPhase::Moved, 2, Vec2::splat(8.0), now);
        assert_eq!(p.px, Some(Vec2::ONE));
        assert!(p.take_jump() && !p.take_jump());
        p.touch(TouchPhase::Moved, 1, Vec2::splat(2.0), now);
        assert_eq!(p.px, Some(Vec2::splat(2.0)));
        p.touch(TouchPhase::Ended, 1, Vec2::splat(2.0), now);
        assert_eq!(p.px, None);
    }

    #[test]
    fn a_short_still_tap_clicks_and_a_drag_or_hold_does_not() {
        use web_time::Duration;
        let stir = Stir::default();
        let ms = |n| Duration::from_millis(n);
        let t0 = Instant::now();
        let mut p = Pointer::default();
        // A tap: 3 px in 0.1 s, at scale 2 (6 physical px).
        p.touch(TouchPhase::Started, 1, Vec2::new(100.0, 100.0), t0);
        p.touch(TouchPhase::Moved, 1, Vec2::new(106.0, 100.0), t0 + ms(50));
        p.touch(TouchPhase::Ended, 1, Vec2::new(106.0, 100.0), t0 + ms(100));
        assert_eq!(p.take_clicks(&stir, 2.0), vec![Vec2::new(106.0, 100.0)]);
        assert!(p.take_clicks(&stir, 2.0).is_empty());
        // A drag that comes back to where it started still moved too far.
        p.touch(TouchPhase::Started, 1, Vec2::new(100.0, 100.0), t0);
        p.touch(TouchPhase::Moved, 1, Vec2::new(160.0, 100.0), t0 + ms(50));
        p.touch(TouchPhase::Ended, 1, Vec2::new(100.0, 100.0), t0 + ms(100));
        // A hold.
        p.touch(TouchPhase::Started, 1, Vec2::new(100.0, 100.0), t0);
        p.touch(TouchPhase::Ended, 1, Vec2::new(100.0, 100.0), t0 + ms(900));
        // A cancelled touch.
        p.touch(TouchPhase::Started, 1, Vec2::new(100.0, 100.0), t0);
        p.touch(TouchPhase::Cancelled, 1, Vec2::new(100.0, 100.0), t0 + ms(50));
        assert!(p.take_clicks(&stir, 2.0).is_empty());
    }

    #[test]
    fn a_left_press_clicks_where_the_cursor_is() {
        let stir = Stir::default();
        let mut p = Pointer::default();
        // Outside the window: nothing.
        p.press();
        p.px = Some(Vec2::new(5.0, 6.0));
        p.press();
        assert_eq!(p.take_clicks(&stir, 1.0), vec![Vec2::new(5.0, 6.0)]);
    }
}

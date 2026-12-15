# entry-screen

The click-to-start screen shown before the scene: a short description and a prompt, drawn in glowing stroke-font lines over the live scene dimmed. A click, a tap, or Enter/Space enters and fades the text out. Entering also starts the [audio](audio.md). Built in M6.

## Files

- `src/entry/mod.rs`: `EntryScreen` (waiting, fade, zoom), `DESCRIPTION`, `PROMPT`, text wrapping and centring
- `src/entry/stroke_font.rs`: the Hershey simplex font for printable ASCII as Rust consts, with its licence notice
- `src/app.rs`: which events enter (`enters`), the entry hook (`Running::enter`), and keeping the pointer from the scene
- `src/gpu/lines.rs`, `shaders/lines.wgsl`: screen-space segments and the scene's brightness ([line-renderer](line-renderer.md))
- `src/gpu/renderer.rs`: passes the zoom, brightness and text on to the camera and the line renderer
- `src/scene/camera.rs`: `Camera::set_zoom`
- `src/platform/web.rs`, `src/platform/native.rs`: `set_canvas_label` and `reduced_motion`
- `src/platform/headless.rs`: `--entry`

## How it works

- **Why it exists.** Browsers block audio until the user clicks, so the web needs a gate. Desktop shows the same screen, so the outputs stay equivalent ([decisions](../decisions.md): Q15, Q17).
- **State.** `Running::entry` holds an `EntryScreen` from the first frame until the fade has ended, then `None`. The scene renders and simulates as usual underneath.
- **Input.** While the screen waits (`is_waiting`), events don't reach `Pointer`, so there is no stirring and no cursor ring. A left mouse press, a finger lifting (`TouchPhase::Ended`), or a press of Enter, numpad Enter or Space enters. A finger enters as it lifts because browsers don't count a touch going down as a user gesture. Winit's synthetic key presses (window focus) and key repeats don't count. During the fade, input goes to the scene again.
- **Entry hook.** `Running::enter` runs inside the input event. On the web, winit calls the app from within the DOM event handler, so the [audio](audio.md) starts there with no extra listener.
- **Text.** `DESCRIPTION` (`<placeholder>` until the owner writes it) and `PROMPT` are wrapped at spaces (a word wider than a line is split), each line centred, a blank line between the two, the block centred in the view. The cap height is `size` scaled by how the viewport compares with `reference_size`, within `scale_range`; a block taller than the view shrinks. A character the font lacks is drawn as a box. Each glyph stroke becomes `SCREEN` [segments](line-renderer.md) of the `text` material, with round ends.
- **Dimming.** The line shader multiplies everything but screen-space segments by the scene's brightness, `dim` while waiting. Everything in the HDR target is lines, so this dims the scene before bloom and leaves the text alone, which a multiply in the composite could not.
- **Fade.** On entering, the text fades out and the scene comes up over `fade_time`, both on a smoothstep. The prompt pulses with `pulse_period` and `pulse_depth`.
- **Zoom.** The entry screen frames the scene `zoom` times closer; on entering, the camera eases to the locked view over `zoom_time`. It's the only camera motion in the project ([decisions](../decisions.md): Camera). With `zoom` at 1, or when the browser asks for reduced motion, the camera stays still.
- **Accessibility.** Canvas text is invisible to screen readers; on the web the description is the canvas's `aria-label`.

## Config / tunables

In `Palette` (`src/params.rs`, [tunables](tunables.md)).

| Key | File | Default | Effect |
| --- | --- | --- | --- |
| `lines.text` | `src/params.rs` | (0.86, 0.92, 1.0) × 0.8, 1.3 px | The text's colour, intensity and line width |
| `entry.size` | `src/params.rs` | 20 | Cap height in logical px at `reference_size` |
| `entry.reference_size` | `src/params.rs` | (900, 650) | Viewport at which the text has that size |
| `entry.scale_range` | `src/params.rs` | (0.7, 1.8) | Smallest and largest scaling of the text |
| `entry.max_width` | `src/params.rs` | 620 | Widest line, in logical px at the unscaled size |
| `entry.width_share` | `src/params.rs` | 0.86 | Most of the viewport the text may cover, across and down |
| `entry.line_height` | `src/params.rs` | 2.1 | Baseline spacing in cap heights |
| `entry.pulse_period` | `src/params.rs` | 3.0 | Period of the prompt's pulse, in seconds |
| `entry.pulse_depth` | `src/params.rs` | 0.55 | How much the prompt dims in its pulse |
| `entry.dim` | `src/params.rs` | 0.22 | Scene brightness behind the text |
| `entry.fade_time` | `src/params.rs` | 1.5 | Seconds for the fade |
| `entry.zoom` | `src/params.rs` | 1.1 | Framing on the entry screen; 1 turns the zoom off |
| `entry.zoom_time` | `src/params.rs` | 2.5 | Seconds to reach the locked view |

## Tests

- `src/entry/mod.rs` unit tests: wrapping (greedy, long words split), centring and fit at five viewport shapes, size limits, the fade and zoom from waiting to done, reduced motion.
- `src/entry/stroke_font.rs`: every printable ASCII character has a glyph; others give the box; capitals stand on the baseline.
- `src/platform/headless.rs` GPU test: at scale 1 and 2, the text's strokes are bright on the entry screen and mostly not in the running scene.
- By hand, headless (desktop, Apple M3): readable at 1280×800, 390×844 @2×, 2560×1080, 844×390 and 640×400 @3×.
- By hand, web (headless Chrome over CDP): DPR 1 and a 500×900 window @2×; mouse, emulated touch, Enter and Space enter, each inside its DOM event; a finger going down doesn't; moving the mouse on the entry screen does nothing; `aria-label` is set; reduced motion keeps the framing; the fade and zoom run.
- By hand, desktop window: entering, the fade and the scene afterwards (checked by the owner).

## Changes

- 2026-12-13: Doc created from the resolved decisions; nothing built yet.
- 2026-12-14: M6: the stroke font, layout, screen-space text, dimming, entering, the fade, the zoom and `--entry`. Dimming is in the line shader, not the composite as planned. Web (headless Chrome): 60 fps on the entry screen, during the fade and after. Desktop, headless at 2560×1600: about 2.4 ms a frame with and without the entry screen.
- 2026-12-14: M6 done: the desktop window checked by the owner; the M6 todo is closed.

## Gotchas

- The font data's licence notice (top of `stroke_font.rs`) must stay with it.
- `JOINT` doesn't suit text: its square cuts notch curves and clip stroke ends. The text uses round ends; it is near white, so the overlaps don't show.
- If the stroke font's typography turns out too limited, an HTML overlay in `index.html` is a small local switch, but it bends the "HTML is only the canvas" convention in [AGENTS.md](../../AGENTS.md) ([decisions](../decisions.md): Q17).

# Vision

What the scene is and what it should feel like. Design decisions are in [decisions.md](decisions.md), and the plan for building it is in [roadmap.md](roadmap.md).

## What it is

A real-time 3D scene with a fixed isometric camera. Wind blows across a frozen lake. A late-1800s wooden surveyor's level stands on a tripod on the ice, just off the near shore. It shines a laser across the lake toward a levelling staff among the trees on the far shore, aimed at the red-and-white mark on the staff. The wind makes the ice wobble, the wobbling ice tilts the tripod, and the beam wanders off the mark. (A rule that it never hits the mark is off for now; see [decisions](decisions.md): Never hit.)

Everything is drawn as bright lines on black: surfaces are grids, the wind is particle trails, and the beam is a glowing line that lights up whatever it lands on. You can partly steer the wind with the cursor. Otherwise the wind and the miss are random. You hear the wind and the ice groaning, all synthesized. A short click-to-start screen comes first, drawn in the same glowing lines.

It ships in two forms that work the same way: a native desktop window, and a web page that runs the same Rust code as WebAssembly (wasm) and draws to a canvas.

## The story

**Tiny wobble here, big miss there.** The miss distance is roughly the distance across the lake times the tangent of the tilt, so a barely visible tilt at the tripod becomes a big miss at the trees. The viewer should be able to connect the two: the wind they see in the trails rocks the ice, the ice rocks the tripod, and the beam swings up and down. Stirring the wind near the tripod makes it swing wider. The landing spot wanders, sometimes crossing the mark, but never resting there for long.

## Composition

```
   screen top-left
        ▲  FAR SHORE: snow grid, deep treeline on a rising slope, levelling staff
        │     ╲  beam lands here, near the aim mark
        │      ╲
        │   LAKE: ice grid, wobbling      ~~~> wind particle trails
        │        ╲
        │         ╲  straight beam, aimed by the tilting instrument
        │          ╲
        │      ⟂ tripod + wooden level, standing ON the ice near the edge
        ▼  NEAR SHORE: snow grid and drifts, visible just behind the tripod
   screen bottom-right
```

- **Camera:** orthographic, true isometric (35.26° pitch), locked. No zoom, pan or rotate. The cursor affects the wind but never moves the camera.
- **World layout:** the lake's long axis lies along world Z, with the near shore toward +Z and the far shore toward −Z ([decisions](decisions.md): World axes). Under the isometric rotation, −Z runs from the bottom-right of the screen to the top-left, so the beam crosses the screen diagonally.
- **Wind:** the autonomous wind blows along world +X + Z, left to right on screen, crossing the beam at about 45° ([decisions](decisions.md): Q23). Its swells tip the tripod front to back, which tips the beam up and down: the misses land above and below the mark, while the tripod's head also sways a little from side to side ([decisions](decisions.md): Miss direction).
- **Backstop:** behind the staff the far shore rises into a deep, wooded slope, so every miss lights up a tree, the hillside, the staff or the snow, never the sky ([decisions](decisions.md): Q24).
- **Scale is artistic, not real.** An orthographic view has no perspective, so the level would be invisible at true scale against a lake hundreds of metres wide. The lake is compressed and the instrument enlarged to about 2–3× its true scale, both tunable ([decisions](decisions.md): Q4).

## Non-goals

- Camera control of any kind.
- Physical accuracy. Scale, wobble and tilt are exaggerated for readability.
- The beam ever hitting the aim mark.
- Asset files. Everything is procedural.

# Roadmap

Milestones in order. Each one is a todo, with its steps and "done when" criteria in its file. Progress is tracked in [TODO.md](TODO.md). A milestone's todo file is created when it is picked up; until then its row here is the plan.

**Each milestone is done only when it works in both the desktop window and the browser.**

| M | Todo | Goal |
| --- | --- | --- |
| M0 | app-shell-m0-skeleton (done 2026-12-13; see [app-shell](features/app-shell.md)) | Both the desktop window and the web canvas open, with the async GPU setup, the isometric ortho camera, the HDR target and tonemap, and test axes. The cursor position is projected onto the ground plane and shown as a dot. |
| M1 | line-renderer-m1-the-look (done 2026-12-14; see [line-renderer](features/line-renderer.md)) | Thick glowing anti-aliased lines, the occluder pass and bloom work, and a flat test grid looks right. The `Palette` struct exists, and debug desktop builds hot-reload it from `tunables.ron`. |
| M2 | scenery-m2-static-scene (done 2026-12-14; see [scenery](features/scenery.md)) | Lake SDF and ice grid, both shores with drifts, trees, the levelling staff and its aim mark, and the tripod and level on the ice are in place, with occluders working. The composition is locked. |
| M3 | wind-m3-wind (done 2026-12-14; see [wind](features/wind.md)) | The shared wind field exists. GPU particles draw trails and respawn upwind. Cursor stirring works. |
| M4 | ice-m4-ice-motion (done 2026-12-14; see [ice](features/ice.md)) | The heightfield sim is forced by wind and stirring, and it displaces the grid. The readback of the tripod-foot heights works on both platforms. |
| M5 | beam-m5-tripod-and-beam (done 2026-12-14; see [beam](features/beam.md)) | Tripod tilt dynamics work. The beam is cast and lands, and the impact light, flare and sparks work. The spirit bubble drifts. The never-hit constraint is built but off ([decisions](decisions.md): Never hit). |
| M6 | entry-screen-m6-entry-screen (done 2026-12-14; see [entry-screen](features/entry-screen.md)) | The click-to-start screen works on both outputs: stroke-font text over the dimmed live scene, with `<placeholder>` description text, and a click or tap enters and fades it out. The camera eases into the locked view on entering. |
| M7 | audio-m7-sound (done 2026-12-14; see [audio](features/audio.md)) | The `cpal` stream starts on the entry click on both outputs. The wind voice follows the wind at the tripod, and crack events make ice groans. No clicks in the browser. |
| M8 | general-m8-polish (done 2026-12-14; see [app-shell](features/app-shell.md)) | Parameters and colours are tuned and performance is checked, including on a laptop GPU in the browser. The WebGPU-unavailable message works, and an optional video capture exists. |

## Risks

- **Line density vs. clarity:** grids, trails and trees can all blur together once bloom is on. Plan per-layer intensity budgets ([tunables](features/tunables.md)).
- **Scale cheat:** the lake has to look big while the level and the aim mark stay readable. Settle the composition with static geometry in M2 before building any sim.
- **Showing the cause:** the tripod's tilt is tiny, while the miss is large. Viewers have to connect the two. The levers: exaggerate the wobble and make the spirit bubble drift. A ghost aim line was ruled out ([decisions](decisions.md): Q5, Q14).
- **Readback on the web:** an async buffer readback through WebGPU should be fine for 3 floats. If it adds stutter, a fallback is to evaluate a matching analytic wave function on the CPU at the three feet ([instrument](features/instrument.md)).
- **Browser performance:** particle count and bloom resolution may need to scale down on the web. Make both adjustable at runtime.
- **Audio on the web:** `cpal` schedules audio from the main thread, so slow frames can click. Raise the buffer size, or move the synth into an AudioWorklet ([audio](features/audio.md)).
- **Moiré** on dense grids under isometric projection ([scenery](features/scenery.md#gotchas)).

## Later

Not scheduled. Move an item into a todo when it is picked up.

- A WebGL2 fallback, with CPU versions of the particles and the ice (Q1).
- Turn the never-hit circle back on (`beam.forbidden_factor`, about 1.5), if wanted.

# audio

Procedural sound: wind that follows the wind at the tripod, a crackle that follows each running crack of the ice, a groan before each natural one, and the rustling of the trees, synthesized in Rust and played through `cpal` on both outputs. M mutes. Built in M7.

## Files

- `src/audio/mod.rs`: `Audio`, the `cpal` output stream, and the channel from the app to the callback
- `src/audio/synth.rs`: `Synth`: the wind, ice and tree voices, the mix and the limiter
- `src/app.rs`: starts the stream on entering (`Running::enter`), sends each frame's news, the M key
- `src/gpu/renderer.rs`: turns the cracks' sounds into `Strike`s and their growing arms into `Tip`s (`Renderer::take_strikes`, `Renderer::tips`)
- `src/sim/cracks.rs`: `Sound` and `Running`, and when the ice groans ([ice](ice.md#cracks))
- `src/platform/web.rs`, `src/platform/native.rs`: `audio_buffer_size` and `on_visibility_change`
- `src/params.rs`: `Audio`

## How it works

### Output

- One implementation for both outputs: CoreAudio on macOS, WebAudio on the web (`cpal`'s `wasm-bindgen` feature, set in `Cargo.toml`) ([decisions](../decisions.md): Q15, Q18, Q19).
- Browsers only allow audio after a user gesture, so `Audio::start` is called from `Running::enter`, inside the event that leaves the [entry-screen](entry-screen.md). Desktop does the same. The stream uses the device's default sample rate and channels, as `f32`: left and right go to the first two channels, or are averaged into one.
- Without an output device, or if the stream fails, a warning is logged and the scene runs silent.
- A hidden tab suspends the stream and resumes it when shown. The desktop keeps playing.
- A hidden or out-of-view window draws no frames, so no more `Audio::update`s arrive. When winit reports it occluded (or a frame is refused as occluded), `Audio::hush` empties the tip slots, so no crackle carries on. The wind and trees keep sounding at their last level. An arm still growing when the window comes back snaps again as it retakes a slot.
- The headless run never creates an `Audio`.

### From the sim to the audio thread

- Each frame `Audio::update` stores the tripod's wind speed (from the [readback](instrument.md#readback)) and `Params::audio` in atomics, writes the growing arms into the tip slots, and pushes the frame's strikes (cracks' and clicked trees') into a lock-free queue of 16, which drops when full. The callback never locks, allocates or blocks. A settings change may be seen half done for one buffer.
- **Strikes** are the one-off sounds, from `Cracks::take_sounds` ([ice](ice.md#cracks)): a `StrikeKind::Groan`, sent `groan_lead` before a natural crack breaks (`breaks`) or before the ice holds, and a `StrikeKind::Snap` for a click that grew no arm.
- **Tips** are the arms still growing, from `Cracks::running`: `MAX_TIPS` (8, in `src/audio/mod.rs`) slots, each a `Tip` with the arm's id, the pan and distance of its tip, the tip's speed (0 while it pauses), its burst's legs and spread time, and how many runs it has set off on. An arm keeps its slot until it is fully grown; an empty slot has id 0; a ninth growing arm isn't heard until a slot frees. The run count is there because the web reads the slots once a buffer (85 ms), which a short run can begin and end within.
- Pan is where a sound shows across the screen; distance is from the tripod; a strike's strength is `ice.crack_strength` against the default.

### Voices and mix

- **Wind:** noise through a biquad low-pass, plus a narrow band-pass whistle above it. Its speed over `wind_reference` is smoothed per sample and sets the cutoff, the level and the whistle. The level never falls below `wind_floor`, so lulls stay audible. Left and right have their own noise. Filter coefficients update every 16 samples. The speed includes stirring, so stirring near the tripod is heard.
- **Ice groan:** the lead-up to a natural crack. A creak (slowing pulses and noise through a resonance that sweeps down `creak_hz`) swells over `groan_lead` and peaks there, where the crack breaks; a sine thump then drops an octave to `boom_hz` and both die away over `groan_decay`. A groan that holds has no thump. Each varies its pitch and decay. The voice counts the lead in samples, `Cracks` in sim time.
- **Crackle:** one voice per tip slot, modelled on a recording of cracking lake ice: bright clicks at random times, each a noise burst through its own resonance, with a pitch from `crackle_band`, a length from `crackle_click_time` and a size that is mostly small and now and then large (6 ring at once). A new arm snaps and then showers clicks while its burst spreads, more for more legs. Each run opens with a snap, a broad burst with a low knock under it (`crackle_body`), then a stream of clicks (for at least `crackle_min_run`); a pause keeps a sparse tick stream; an empty slot adds nothing more. Pan and level glide after the tip. Two more voices play lone snaps. While a snap sounds, the groans' thumps are ducked under it.
- **Rustle:** `Leaves`, a stream of tiny clicks in `rustle_band`, now and then a lower knock of a branch, over a hiss that swells and sinks about ten times a second. Two play all the time (left and right), as loud as `rustle_bed` and growing with the square of the wind's smoothed speed. A click on the trees sends a `StrikeKind::Rustle`, a burst that rises fast and dies over `rustle_decay`, panned to the clump and quieter with its distance (`rustle_near`); 3 at once, and another takes the quietest's place. No echo.
- **Echo:** the crackle and snaps (not the groan, the wind or the rustle) ring out through four damped combs on each side, dying over `crackle_echo_time`.
- **Mix:** voice gains, then the master gain, faded by M and faded in from the start. Every ice sound has an equal-power pan and one distance falloff (`groan_near`). A soft limiter leaves levels below 0.7 alone and keeps the output within [-1, 1]. A non-finite sample restarts the voices.

Factors that follow from the settings (`Factors`, `Echo::tune`) are worked out when the settings arrive, once a buffer, so no sample calls `powf` or `exp` for a decay. The one `powf` left a sample is the sweep of a sounding groan: held between retunes it would shift the creak's pulses.

Levels and filter states that decay toward zero are set to zero below `SILENT` (1e-15), before they can become denormals.

## Config / tunables

In `Params` (`src/params.rs`, [tunables](tunables.md)). On a debug desktop build `tunables.ron` changes them live.

| Key | File | Default | Effect |
| --- | --- | --- | --- |
| `audio.web_buffer_frames` | `src/params.rs` | 4096 | The web's buffer in frames, clamped to 256–16384; the desktop uses the device's own |
| `audio.max_groans` | `src/params.rs` | 4 | Most groans at once, up to 8; more cracks are not heard |
| `audio.master` | `src/params.rs` | 0.8 | Gain of the whole mix |
| `audio.wind_gain` | `src/params.rs` | 0.8 | The wind voice's gain |
| `audio.ice_gain` | `src/params.rs` | 0.8 | The ice voice's gain |
| `audio.wind_reference` | `src/params.rs` | 9.0 | Wind speed at the tripod that plays at full level, m/s |
| `audio.wind_floor` | `src/params.rs` | 0.35 | Level kept in a lull, as a share of full, 0–1 |
| `audio.wind_exponent` | `src/params.rs` | 1.2 | How steeply the level rises with the speed, above the floor |
| `audio.wind_cutoff` | `src/params.rs` | (150, 900) | Low-pass cutoff in still air and at the reference speed, Hz |
| `audio.wind_whistle` | `src/params.rs` | 0.12 | Level of the whistle above the wind |
| `audio.wind_smoothing` | `src/params.rs` | 0.6 | Time constant of the wind's changes, s |
| `audio.groan_near` | `src/params.rs` | 18.0 | Distance from the tripod at which a crack is half as loud, m |
| `audio.groan_decay` | `src/params.rs` | 0.5 | Time a groan takes to die away after its peak, s (±30% per crack) |
| `audio.groan_lead` | `src/params.rs` | 2.0 | How long the ice groans before a natural crack breaks, s |
| `audio.groan_hold` | `src/params.rs` | 0.25 | Share of all groans that hold, with no crack, 0–0.9 |
| `audio.groan_pan` | `src/params.rs` | 0.85 | How far a crack at the screen's edge is panned, 0–1 |
| `audio.boom_hz` | `src/params.rs` | 55.0 | Pitch the thump falls to, Hz |
| `audio.creak_hz` | `src/params.rs` | (650, 160) | The creak's sweep, from and to, Hz |
| `audio.crackle_gain` | `src/params.rs` | 1.0 | The crackle's gain, within `ice_gain` |
| `audio.crackle_band` | `src/params.rs` | (1500, 14000) | The pitches its clicks are spread over, Hz |
| `audio.crackle_density` | `src/params.rs` | (60, 14) | Clicks a second while a tip runs, and while it pauses |
| `audio.crackle_click_time` | `src/params.rs` | (0.006, 0.07) | Times a click takes to die away, shortest and longest, s |
| `audio.crackle_q` | `src/params.rs` | 2.5 | How narrowly each click rings at its pitch |
| `audio.crackle_click` | `src/params.rs` | 0.6 | Level of a click while a tip runs |
| `audio.crackle_pause` | `src/params.rs` | 0.3 | Level of a click while a tip pauses |
| `audio.crackle_snap` | `src/params.rs` | 1.6 | Level of the snap that opens each run (each 40–100% of it) |
| `audio.crackle_snap_time` | `src/params.rs` | 0.04 | Time the snap takes to die away, s |
| `audio.crackle_body` | `src/params.rs` | 1.0 | Level of the low knock under a snap, against the snap |
| `audio.crackle_body_hz` | `src/params.rs` | (300, 1200) | The knock's pitches, Hz |
| `audio.crackle_body_time` | `src/params.rs` | 0.14 | Time the knock takes to die away, s |
| `audio.crackle_echo` | `src/params.rs` | 0.5 | Level of the crackle's echo |
| `audio.crackle_echo_time` | `src/params.rs` | 0.8 | Time the echo takes to die away, s |
| `audio.crackle_min_run` | `src/params.rs` | 0.05 | Least time the running clicks play after a snap, s |
| `audio.crackle_shower_density` | `src/params.rs` | 100 | Clicks a second per leg while a new crack's burst spreads |
| `audio.crackle_shower_level` | `src/params.rs` | 0.6 | Level of those clicks |
| `audio.rustle_gain` | `src/params.rs` | 1.0 | Gain of all the rustling |
| `audio.rustle_click` | `src/params.rs` | 3.0 | Level of a click's rustle |
| `audio.rustle_bed` | `src/params.rs` | 0.12 | Level of the rustling that follows the wind |
| `audio.rustle_band` | `src/params.rs` | (1800, 9000) | The leaves' pitches, Hz |
| `audio.rustle_density` | `src/params.rs` | 260 | Leaves and twigs a second in a full rustle |
| `audio.rustle_decay` | `src/params.rs` | 1.6 | Time a click's rustle takes to die away, s |
| `audio.rustle_near` | `src/params.rs` | 45.0 | Distance from the tripod at which a rustle is half as loud, m |
| `audio.mute_fade` | `src/params.rs` | 0.015 | Time constant of the M key's fade, s |
| `audio.fade_in` | `src/params.rs` | 1.5 | Fade in from the start, s |
| `audio.wind_q` | `src/params.rs` | 0.8 | Resonance of the wind's low-pass |
| `audio.wind_whistle_ratio` | `src/params.rs` | 2.3 | The whistle's pitch over the wind's cutoff |
| `audio.wind_whistle_q` | `src/params.rs` | 7.0 | How narrowly the whistle rings |
| `audio.groan_spread` | `src/params.rs` | 0.25 | How far each groan's pitch varies, either way |
| `audio.boom_gain` | `src/params.rs` | 1.6 | The thump's level |
| `audio.boom_drop` | `src/params.rs` | 12.0 | How fast the thump falls its octave, per second |
| `audio.creak_gain` | `src/params.rs` | 2.5 | The creak's level |
| `audio.creak_q` | `src/params.rs` | 14.0 | How narrowly the creak rings |
| `audio.creak_noise` | `src/params.rs` | 0.6 | Noise roughening the creak's pulses |
| `audio.crackle_snap_q` | `src/params.rs` | 0.5 | How narrowly a snap rings |
| `audio.crackle_body_q` | `src/params.rs` | 9.0 | How narrowly the knock rings |
| `audio.crackle_echo_damping` | `src/params.rs` | 0.6 | Share of the highs each echo keeps, 0–1 |
| `audio.rustle_attack` | `src/params.rs` | 0.06 | Rise of a click's rustle, s |
| `audio.twig_share` | `src/params.rs` | 0.03 | Share of rustle clicks that are a branch |
| `audio.twig_hz` | `src/params.rs` | (350, 900) | The branches' pitches, Hz |

`web_buffer_frames` takes effect when the stream starts, so on the web it is the compiled default.

## Tests

- `src/audio/synth.rs` offline renders: the output stays within [-1, 1] under random settings and has no NaN; the wind's level and brightness rise with its speed and a lull is quiet but not silent; a groan swells to its peak at the break, then dies, panned to its side, and one that holds has no thump; far groans are quieter and only `max_groans` play; a new arm showers, denser with more legs; the crackle snaps as a run starts, even one missed between buffers, ticks in a pause, stops when its slot empties and sits above the groan's pitch; a lone snap plays once; the thump ducks under a snap; mute fades and returns; a rustle is panned, dies away and ends, and only 3 play; the bed grows with the wind.
- `src/audio/mod.rs`: a full queue drops rather than blocks; an arm keeps its tip slot while it grows; the settings survive the atomics.
- `src/sim/cracks.rs`: when the ice groans and what follows ([ice](ice.md#tests)).
- By hand, web (headless Chrome over CDP, 48 kHz, watching what WebAudio is given): no `AudioContext` before entering, running after a click; 60 fps; no late buffers or gaps in normal play, while stirring, or with the main thread blocked 40 ms in every 80 ms; one 600 ms stall gave 11 late buffers and then recovered; M gives exact silence and comes back; another tab suspends it and returning resumes it. Peak level 0.49.
- By hand, crackle and groans, web (headless Chrome over CDP, 1280 × 800, watching what WebAudio is given): a click on the ice gives an opening snap, a sharp peak at each restart, ticks between, then quiet; over 6 minutes, three natural cracks snapped and boomed; no late buffers or console errors. The groan's swell did not stand clear of the wind in these figures.
- By hand, desktop, with the master gain at 0: the stream opens and the callback takes a crack from the queue. Synthesis of the wind and four groans takes about 7 ms per second of audio (release).
- By ear and in the desktop window: the owner confirmed that everything works (2026-12-14).
- Crackle and lead-up groan by ear, desktop window and browser: the owner confirmed the tests are done (2026-12-14).
- Crackle while hidden, web (headless Chrome, the page in a cross-origin iframe scrolled out of view while cracks ran, no frames drawn): the sharpest sample-to-sample jump per buffer averaged 0.075 before the fix and 0.054 after, the same as wind and trees alone. In a same-origin iframe, Chrome keeps drawing and nothing goes stale.
- Not checked: hiding the desktop window while a crack runs.
- Not checked: a machine with no audio device; Safari and Firefox.

## Changes

- 2026-12-13: Doc created from the resolved decisions; nothing built yet.
- 2026-12-14: M7: the stream, the channel, both voices, the mix, the M key and tab suspension. Web (headless Chrome): 60 fps with sound on. Web buffer 4096 frames (85 ms); about 120 ms from synthesis to the speaker there.

- 2026-12-14: A more continuous wind, after the owner found the tone right but too often quiet: `wind_floor` added, `wind_exponent` 1.8 → 1.2, `wind_smoothing` 0.15 → 0.6 s.

- 2026-12-14: M7 done: confirmed by the owner; the M7 todo is closed.

- 2026-12-14: A crackle follows each running crack, and the groan is now the lead-up to a natural crack (`audio-crack-sounds` todo). Web (headless Chrome, frame cap off): about 845 fps idle and 808 with 12 cracks clicked, worst frame 20 ms. The desktop window was not opened.

- 2026-12-14: The trees rustle: a bed that follows the wind and a burst for each click (`scenery-tree-rustle` todo). Offline at a 6.5 m/s wind, RMS: wind 0.055, bed 0.018, a click's burst 0.075. Not listened to.
- 2026-12-14: `audio-crack-sounds` todo completed: the owner confirmed the remaining checks, and the todo is closed.

- 2026-12-14: Fixed the crackle carrying on at the last tips while the window was hidden.

- 2026-12-14: Decay factors and the wind's level worked out per buffer or retune instead of per sample. Native release (Apple M3, 24 s of audio): 1.42% → 0.68% of a core idle, 1.45% → 0.74% with eight arms, four groans and a rustle. Output matches the old to within 0.0002.

- 2026-12-14: Decayed levels and filter states are flushed to zero. This costs about 0.2% of a core natively (0.68% → 0.87% idle). What it saves on x86 in a browser is unmeasured: no x86 machine was available.

- 2026-12-14: Values set by eye or ear that were written into the code became tunables, with the same defaults.
- 2026-12-14: M8: `audio::Offline` renders the same sound with no device, for the headless run's WAV ([app-shell](app-shell.md#headless-run)).

## Gotchas

- On the web, `cpal` fills buffers from the main thread. A stall longer than about one buffer leaves a gap, then a short overlap while the backend catches up with the clock. First raise `web_buffer_frames`; if that's not enough, move the same synth into an AudioWorklet ([decisions](../decisions.md): Q18).
- The web reads the tip slots once a buffer, so the crackle follows the tip in 85 ms steps there.
- The buffer also delays the sound behind the picture, so a larger one puts a groan further behind its flash. A groan's lead absorbs this; a click's snap does not.
- Start the stream inside the input event itself, not a frame later, or the browser may block it.
- `params::Audio` crosses to the callback as 32-bit words: keep its fields `f32` or `u32`.
- 2026-12-14: The crackle remade after a recording of cracking lake ice the owner gave (not in the repo): higher, each click its own pitch and size, a knock under each snap, and an echo. Against it, offline (10 s of several arms at 8 m): median pitch 7.6 kHz (recording 6.4, before 4.4), energy above 6 kHz 62% (53%, 30%). Web (headless Chrome, frame cap off): about 830 fps idle and 840 with 12 cracks clicked, worst frame 36 ms once, no late buffers. Not listened to; the desktop window was not opened.

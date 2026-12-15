# Changelog

Newest first. One line per change that a viewer would notice, starting with the feature name ([AGENTS.md](AGENTS.md) rule 6).

## Unreleased

- app-shell: if the graphics device is lost, the desktop starts the scene again and the web page offers a reload; a fix for a possible crash while resizing.
- app-shell: the web page has a tab icon and a description, a clearer message without WebGPU, and one without JavaScript.
- audio: a crack no longer keeps crackling while the window or page is hidden.
- post-processing: the picture no longer freezes after the window is resized away and back again while nothing is being drawn.
- scenery: a clicked tree shakes five times more slowly.
- scenery: the trees sway with the wind and are heard rustling; a click or tap near them shakes a small clump, drops snow from the branches and plays a rustle.
- audio: the crackle sounds more like real lake ice: higher and more varied clicks, a low knock with each snap, and an echo over the lake.
- audio: a running crack now crackles, snapping each time its tip sets off and ticking through the pauses; a natural crack groans for two seconds before it breaks with a boom, and sometimes the ice groans and holds; clicked cracks snap without a groan.
- ice: a crack now pushes the ice down first, and it springs back up.
- ice: every crack now bursts outward from where it starts, in jagged legs with forks and broken rings.
- ice: the ice starts without cracks; click or tap the lake to crack it there, and click near a crack to branch off it. A crack runs out in stutters, the ice heaving and groaning each time it sets off, and refreezes a few minutes after you leave it.
- ice: natural cracks are much rarer, about one every two minutes, and none in the first minute.
- audio: entering starts the sound: wind that rises and brightens with the wind at the tripod, and a groan from the side where the ice cracks; the wind carries on softly through lulls; M mutes, and a hidden tab goes quiet.
- entry-screen: both outputs open on a description and "enter the experience" over the dimmed scene; a click, tap, Enter or Space fades it out and eases the camera into place.
- beam: a red laser leaves the level and lands around the mark on the staff, swinging above and below as the ice moves; it lights up what it hits, with a flare and sparks.
- instrument: the tripod rocks and sways with the ice under its feet, and the spirit bubble drifts.
- ice: the lake moves in slow swells pushed by the wind, and harder where you stir it.
- ice: pressure ridges and cracks lie on the ice; now and then one cracks, flashes and sends a ripple out.
- wind: the cursor stirs much harder, and lands on the hillside where you point.
- wind: the wind follows the hillside and slows among the trees.
- wind: snow-laden wind blows left to right across the lake in glowing trails, with gusts and turbulence, different every run (`?seed=` on the web repeats one).
- wind: moving the cursor or dragging a finger stirs the wind nearby, and it settles again in a few seconds; a faint ring on the ground replaces the cursor dot.
- scenery: the frozen lake with its ice grid and shoreline, snow shores, a wooded slope of conifers across the water, and the surveyor's staff with its red-and-white aim mark.
- instrument: the wooden level on its tripod stands on the ice by the near shore, aimed at the mark.
- line-renderer: lines thin in small windows and on phones, so the grids stay clear.
- line-renderer: every line is drawn thick, anti-aliased and glowing, at the same width on any screen; solid objects hide the lines behind them.
- post-processing: bloom, film grain and a vignette; the scene glows.
- tunables: on a debug desktop build, editing `tunables.ron` in the repo root changes colours, line widths and bloom live.
- app-shell: the desktop window and the web page both open, showing the scene through the fixed isometric camera, re-fitted to any window size, with a dot that follows the cursor across the ground.
- app-shell: browsers without WebGPU show a short message instead of a black canvas.
- post-processing: the scene is drawn into an HDR target and tonemapped to the screen.

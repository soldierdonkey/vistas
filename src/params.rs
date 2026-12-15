//! Every number set by eye ([tunables](../docs/features/tunables.md)): `Palette`
//! (colours, intensities, line widths, bloom and the composite) and `Params`
//! (physics). Defaults are compiled in, so the web build reads no file. Debug
//! desktop builds overlay `tunables.ron` from the repo root, live
//! (`platform::TunablesFile`); any field it leaves out keeps its default.

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

/// Everything `tunables.ron` can set. The file looks like
///
/// ```ron
/// (
///     palette: (exposure: 1.2, bloom: (intensity: 0.6)),
///     params: (),
/// )
/// ```
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tunables {
    pub palette: Palette,
    pub params: Params,
}

impl Tunables {
    /// Parse `tunables.ron`. Missing fields keep their defaults; an empty file
    /// gives all defaults. Unknown fields are errors, so typos don't pass silently.
    ///
    /// The file is merged over the defaults as RON values before it is
    /// deserialized. Plain `#[serde(default)]` isn't enough: it would fill
    /// `lines: (ice: (width: 4.0))` from `LineMaterial::default()` rather
    /// than from the ice's own default colour and intensity.
    pub fn from_ron(text: &str) -> Result<Self, String> {
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        let parse = |text: &str| {
            ron::from_str::<ron::Value>(text)
                .map(units_to_maps)
                .map_err(|e| e.to_string())
        };
        let overrides = parse(text)?;
        let mut merged = parse(&ron::to_string(&Self::default()).map_err(|e| e.to_string())?)?;
        merge(&mut merged, overrides);
        merged.into_rust().map_err(|e| e.to_string())
    }
}

/// RON reads `()`, an empty struct, as a unit value.
/// No field here is a unit type, so every unit is an empty struct: make it an
/// empty map, which merges and deserializes like any other struct.
fn units_to_maps(value: ron::Value) -> ron::Value {
    match value {
        ron::Value::Unit => ron::Value::Map(ron::Map::new()),
        ron::Value::Map(map) => ron::Value::Map(map.into_iter().map(|(k, v)| (k, units_to_maps(v))).collect()),
        other => other,
    }
}

/// Overlay `over` onto `base`: maps (structs) merge key by key, recursively;
/// anything else is replaced whole.
fn merge(base: &mut ron::Value, over: ron::Value) {
    match (base, over) {
        (ron::Value::Map(base), ron::Value::Map(over)) => {
            for (key, value) in over {
                match base.get_mut(&key) {
                    Some(slot) => merge(slot, value),
                    None => {
                        base.insert(key, value);
                    }
                }
            }
        }
        (base, over) => *base = over,
    }
}

/// One category of line: every segment drawn with it shares these.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LineMaterial {
    /// Linear RGB, nominally 0–1; `intensity` scales it into HDR.
    pub colour: [f32; 3],
    pub intensity: f32,
    /// Width of the bright core in logical pixels.
    pub width: f32,
}

impl Default for LineMaterial {
    fn default() -> Self {
        Self {
            colour: [1.0, 1.0, 1.0],
            intensity: 1.0,
            width: 1.0,
        }
    }
}

impl LineMaterial {
    const fn new(colour: [f32; 3], intensity: f32, width: f32) -> Self {
        Self {
            colour,
            intensity,
            width,
        }
    }
}

/// Line materials, by `gpu::lines::Material`. The intensities are each layer's
/// budget, so the layers stay distinct under bloom.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LineMaterials {
    /// The ice grid: dim, the biggest layer on screen.
    pub ice: LineMaterial,
    /// The snow grids of both shores and the wooded slope: dimmer and greyer than the ice.
    pub snow: LineMaterial,
    /// The contour where the ice meets the snow.
    pub shoreline: LineMaterial,
    /// The conifers.
    pub tree: LineMaterial,
    /// The tripod legs and the wooden telescope tube.
    pub wood: LineMaterial,
    /// Wood grain along the legs.
    pub grain: LineMaterial,
    /// Clamps, rings, levelling plate and screws, and the spirit vial.
    pub brass: LineMaterial,
    /// The pointed iron feet.
    pub iron: LineMaterial,
    /// The levelling staff and its tick marks.
    pub staff: LineMaterial,
    /// The red quadrants of the aim mark.
    pub vane_red: LineMaterial,
    /// The white quadrants of the aim mark, and its outline.
    pub vane_white: LineMaterial,
    /// The ring on the ground around the cursor.
    pub cursor: LineMaterial,
    /// The wind's particle trails, blowing snow included.
    pub particle: LineMaterial,
    /// The pressure ridges on the ice.
    pub ridge: LineMaterial,
    /// The crack lines on the ice, before an event brightens one.
    pub crack: LineMaterial,
    /// The beam's bright core.
    pub beam: LineMaterial,
    /// The wider, dimmer line around the beam's core.
    pub beam_halo: LineMaterial,
    /// The sparks thrown off the landing point.
    pub spark: LineMaterial,
    /// The entry screen's text.
    pub text: LineMaterial,
    /// The snow that falls from a rustled tree.
    pub fleck: LineMaterial,
}

impl Default for LineMaterials {
    fn default() -> Self {
        Self {
            ice: LineMaterial::new([0.25, 0.55, 1.0], 0.24, 1.0),
            snow: LineMaterial::new([0.62, 0.68, 0.82], 0.16, 1.0),
            shoreline: LineMaterial::new([0.60, 0.82, 1.0], 0.6, 1.3),
            tree: LineMaterial::new([0.22, 0.62, 0.48], 0.13, 1.0),
            wood: LineMaterial::new([1.0, 0.58, 0.24], 0.5, 1.2),
            grain: LineMaterial::new([1.0, 0.50, 0.20], 0.2, 1.0),
            brass: LineMaterial::new([1.0, 0.78, 0.28], 0.55, 1.0),
            iron: LineMaterial::new([0.62, 0.66, 0.75], 0.5, 1.1),
            staff: LineMaterial::new([1.0, 0.90, 0.68], 0.7, 1.0),
            vane_red: LineMaterial::new([1.0, 0.02, 0.01], 1.6, 1.2),
            vane_white: LineMaterial::new([1.0, 0.96, 0.92], 0.75, 1.0),
            cursor: LineMaterial::new([1.0, 0.73, 0.40], 0.35, 1.2),
            particle: LineMaterial::new([0.72, 0.84, 1.0], 0.18, 1.0),
            ridge: LineMaterial::new([0.55, 0.80, 1.0], 0.34, 1.1),
            crack: LineMaterial::new([0.70, 0.92, 1.0], 0.36, 1.0),
            beam: LineMaterial::new([1.0, 0.16, 0.09], 3.2, 1.6),
            beam_halo: LineMaterial::new([1.0, 0.05, 0.03], 0.16, 7.0),
            spark: LineMaterial::new([1.0, 0.55, 0.25], 2.0, 1.2),
            text: LineMaterial::new([0.86, 0.92, 1.0], 0.8, 1.3),
            fleck: LineMaterial::new([0.88, 0.94, 1.0], 0.6, 1.5),
        }
    }
}

/// The soft halo every line gets in its own shader, before bloom.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Glow {
    /// Gaussian radius of the halo beyond the core's edge, in logical pixels.
    pub radius: f32,
    /// Brightness of the halo next to the core, relative to the core.
    pub strength: f32,
}

impl Default for Glow {
    fn default() -> Self {
        Self {
            radius: 1.5,
            strength: 0.15,
        }
    }
}

/// The dual-filter bloom chain ([post-processing](../docs/features/post-processing.md)).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bloom {
    /// How much of the bloom is added to the scene.
    pub intensity: f32,
    /// Spread of the upsample filter, in texels of each level; 1 is the plain dual filter.
    pub radius: f32,
    /// Number of mip levels, each half the size of the one before. More levels: wider glow.
    pub levels: u32,
    /// Size of the first level relative to the HDR target; lower it to save GPU time.
    pub resolution_scale: f32,
}

impl Default for Bloom {
    fn default() -> Self {
        Self {
            intensity: 0.6,
            radius: 1.0,
            levels: 6,
            resolution_scale: 0.5,
        }
    }
}

/// How the particle trails are shaded along their length.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Trail {
    /// Exponent of the fade from head to tail: higher keeps less of the tail.
    pub fade: f32,
    /// How much faster air brightens a trail: 0 is not at all, 1 is in proportion.
    pub gust_glow: f32,
}

impl Default for Trail {
    fn default() -> Self {
        Self {
            fade: 1.3,
            gust_glow: 1.1,
        }
    }
}

/// Where the beam lands ([beam](../docs/features/beam.md)): the light it casts
/// on the lines around it, the flare and the sparks.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Impact {
    /// Linear RGB of the light cast on nearby lines.
    pub colour: [f32; 3],
    /// Brightness that light adds to a line at the landing point.
    pub intensity: f32,
    /// Distance over which it falls off, in metres.
    pub radius: f32,
    /// Length of the flare's longest rays, in metres.
    pub flare_size: f32,
    /// Sparks thrown per second.
    pub spark_rate: f32,
    /// Their starting speed, in m/s.
    pub spark_speed: f32,
    /// Their longest life, in seconds.
    pub spark_life: f32,
    /// Their fall, in m/s².
    pub spark_gravity: f32,
    /// Rays in the flare.
    pub flare_rays: u32,
    /// Width of the flare's centre, as a multiple of the beam's.
    pub flare_core: f32,
    /// Width of its rays, as a multiple of the beam's.
    pub flare_width: f32,
    /// Brightness of its rays, against the beam's.
    pub flare_intensity: f32,
    /// Share by which the rays flicker, 0–1.
    pub flare_flicker: f32,
    /// Length of a spark's streak, as seconds of its flight.
    pub spark_streak: f32,
}

impl Default for Impact {
    fn default() -> Self {
        Self {
            colour: [1.0, 0.22, 0.10],
            intensity: 1.4,
            radius: 3.5,
            flare_size: 1.3,
            spark_rate: 30.0,
            spark_speed: 6.0,
            spark_life: 0.6,
            spark_gravity: 9.0,
            flare_rays: 11,
            flare_core: 3.5,
            flare_width: 0.7,
            flare_intensity: 0.45,
            flare_flicker: 0.3,
            spark_streak: 0.05,
        }
    }
}

/// The entry screen's look ([entry-screen](../docs/features/entry-screen.md)).
/// Its text's colour, intensity and line width are `lines.text`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Entry {
    /// Height of a capital, in logical pixels, in a viewport of `reference_size`.
    pub size: f32,
    /// The viewport, in logical pixels, at which the text has that size.
    pub reference_size: [f32; 2],
    /// The smallest and largest the text is scaled to fit other viewports.
    pub scale_range: [f32; 2],
    /// The widest a line may be, in logical pixels at the unscaled size.
    pub max_width: f32,
    /// The most of the viewport the text may cover, across and down.
    pub width_share: f32,
    /// Distance between baselines, in cap heights.
    pub line_height: f32,
    /// Period of the prompt's pulse, in seconds.
    pub pulse_period: f32,
    /// How much the prompt dims at the bottom of its pulse, 0–1.
    pub pulse_depth: f32,
    /// The scene's brightness behind the text, 0–1.
    pub dim: f32,
    /// Time for the text to fade out and the scene to come up, in seconds.
    pub fade_time: f32,
    /// How much closer the camera is on the entry screen; 1 turns the zoom off.
    pub zoom: f32,
    /// Time the camera takes to reach the locked view, in seconds.
    pub zoom_time: f32,
}

impl Default for Entry {
    fn default() -> Self {
        Self {
            size: 20.0,
            reference_size: [900.0, 650.0],
            scale_range: [0.7, 1.8],
            max_width: 620.0,
            width_share: 0.86,
            line_height: 2.1,
            pulse_period: 3.0,
            pulse_depth: 0.55,
            dim: 0.22,
            fade_time: 1.5,
            zoom: 1.1,
            zoom_time: 2.5,
        }
    }
}

/// Colours and looks. Every colour, intensity, line width and bloom setting is here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Palette {
    pub lines: LineMaterials,
    pub glow: Glow,
    pub bloom: Bloom,
    pub trail: Trail,
    pub impact: Impact,
    pub entry: Entry,
    /// Multiplies the HDR scene before the tonemap.
    pub exposure: f32,
    /// Amplitude of the film grain, in display (sRGB) units.
    pub grain: f32,
    /// How much the corners darken: 0 is none, 1 is black at the corners.
    pub vignette: f32,
    /// Distance over which the ice grid fades out at the shoreline, in metres.
    pub shore_fade: f32,
    /// Logical pixels per metre below which the scene's lines and halos thin in
    /// proportion, so a small view doesn't fill in to a haze.
    pub full_width_zoom: f32,
    /// How many times brighter a crack gets at the moment it cracks, and as
    /// its tip sets off again after a pause.
    pub crack_flash: f32,
    /// How many times brighter the running tip of a crack is than the line behind it.
    pub crack_tip: f32,
    /// How bright the burst around a crack's start is, against its arm.
    pub crack_star: f32,
    /// Length of the bright piece behind a running tip, in metres.
    pub crack_tip_length: f32,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            lines: LineMaterials::default(),
            glow: Glow::default(),
            bloom: Bloom::default(),
            trail: Trail::default(),
            impact: Impact::default(),
            entry: Entry::default(),
            exposure: 1.0,
            grain: 0.03,
            vignette: 0.35,
            shore_fade: 2.0,
            full_width_zoom: 9.0,
            crack_flash: 6.0,
            crack_tip: 3.0,
            crack_star: 0.85,
            crack_tip_length: 0.6,
        }
    }
}

/// Where the static scene stands, in metres ([scenery](../docs/features/scenery.md)).
/// Changing any of these rebuilds the geometry.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Layout {
    /// Lake width along X, in metres, before the outline noise.
    pub lake_width: f32,
    /// Lake length along Z (near shore +Z, far shore −Z).
    pub lake_length: f32,
    /// Low-frequency noise on the lake outline, as a fraction of its radius.
    pub shore_noise: f32,
    /// Snow beyond the lake on each side (±X).
    pub side_margin: f32,
    /// Snow beyond the near shore (+Z).
    pub near_margin: f32,
    /// Ground beyond the far shore (−Z): the treeline and the wooded slope.
    pub far_margin: f32,
    /// Spacing of the ice grid.
    pub ice_cell: f32,
    /// Longest straight piece of an ice grid line, so it can bend with the ice.
    pub ice_step: f32,
    /// Number of pressure ridges on the ice.
    pub ridge_count: u32,
    /// Spacing of the snow grids.
    pub snow_cell: f32,
    /// Height of the tallest snow drifts.
    pub drift_height: f32,
    /// Distance past the far shore where the slope starts to rise.
    pub slope_start: f32,
    /// Height of the slope at the far edge of the ground.
    pub slope_height: f32,
    /// Number of conifers on the far shore and the slope.
    pub tree_count: u32,
    /// Mean tree height.
    pub tree_height: f32,
    /// Distance from the near shoreline out onto the ice to the tripod.
    pub tripod_inset: f32,
    /// Size of the tripod and level relative to life.
    pub instrument_scale: f32,
    /// Distance from the far shoreline back to the levelling staff.
    pub staff_setback: f32,
    /// Size of the levelling staff relative to life (3.2 m).
    pub staff_scale: f32,
    /// Size of the aim mark relative to life (0.24 m across).
    pub vane_scale: f32,
    /// Height of the aim mark's centre above the foot of the staff.
    pub vane_height: f32,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            lake_width: 42.0,
            lake_length: 68.0,
            shore_noise: 0.07,
            side_margin: 9.0,
            near_margin: 8.0,
            far_margin: 28.0,
            ice_cell: 2.5,
            ice_step: 0.8,
            ridge_count: 4,
            snow_cell: 3.0,
            drift_height: 1.3,
            slope_start: 8.0,
            slope_height: 16.0,
            tree_count: 170,
            tree_height: 7.5,
            tripod_inset: 4.0,
            instrument_scale: 3.0,
            staff_setback: 3.0,
            staff_scale: 2.5,
            vane_scale: 9.0,
            vane_height: 5.6,
        }
    }
}

/// The autonomous wind ([wind](../docs/features/wind.md)).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Wind {
    /// The base flow's direction along world (X, Z); the length doesn't matter.
    pub direction: [f32; 2],
    /// The base flow's speed, in m/s.
    pub speed: f32,
    /// Curl-noise turbulence, relative to the base speed.
    pub turbulence: f32,
    /// Size of the turbulent eddies, in metres.
    pub turbulence_size: f32,
    /// How fast the eddies change as they are carried along, in eddies per second.
    pub turbulence_change: f32,
    /// Share of the turbulence that is vertical.
    pub turbulence_vertical: f32,
    /// How much a gust adds to the wind: 0 is steady.
    pub gust_strength: f32,
    /// Length of a gust along the wind, in metres.
    pub gust_size: f32,
    /// Speed at which the gust fronts travel downwind, in m/s.
    pub gust_speed: f32,
    /// Height above the ground over which the flow stops following the terrain, in metres.
    pub terrain_reach: f32,
    /// Share of the speed the forest takes away below the treetops, 0–1.
    pub canopy_drag: f32,
    /// Eddies among the trees, relative to the base speed.
    pub canopy_eddies: f32,
    /// Size of those eddies, in metres.
    pub canopy_eddy_size: f32,
}

impl Default for Wind {
    fn default() -> Self {
        Self {
            direction: [1.0, 1.0],
            speed: 6.0,
            turbulence: 0.35,
            turbulence_size: 11.0,
            turbulence_change: 0.15,
            turbulence_vertical: 0.3,
            gust_strength: 0.9,
            gust_size: 22.0,
            gust_speed: 15.0,
            terrain_reach: 30.0,
            canopy_drag: 0.75,
            canopy_eddies: 0.25,
            canopy_eddy_size: 3.0,
        }
    }
}

/// Cursor stirring (decisions: Q9, Q11).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Stir {
    /// The most stirring can add, as a share of the local autonomous wind.
    pub cap: f32,
    /// Radius of an impulse when dropped, in metres; also the cursor ring's.
    pub radius: f32,
    /// Growth of that radius, in radii per second.
    pub spread: f32,
    /// Time for an impulse to fade to 1/e, in seconds.
    pub decay: f32,
    /// Height over which stirring fades above the ground, in metres.
    pub height: f32,
    /// Wind speed one impulse adds at its centre, for a full-speed cursor, in m/s.
    pub strength: f32,
    /// Cursor speed over the ground that gives full strength, in m/s.
    pub full_speed: f32,
    /// Distance the cursor travels between impulses, in metres.
    pub spacing: f32,
    /// Time over which the cursor's velocity is smoothed, in seconds.
    pub smoothing: f32,
    /// Share of a push against the wind that is turned into eddies, 0–1.
    pub scatter: f32,
    /// Furthest a finger may move and still tap (crack the ice), in logical pixels.
    pub tap_slop: f32,
    /// Longest a finger may stay down and still tap, in seconds.
    pub tap_time: f32,
}

impl Default for Stir {
    fn default() -> Self {
        Self {
            cap: 0.9,
            radius: 5.0,
            spread: 0.4,
            decay: 1.5,
            height: 7.0,
            strength: 8.0,
            full_speed: 20.0,
            spacing: 2.0,
            smoothing: 0.08,
            scatter: 0.8,
            tap_slop: 10.0,
            tap_time: 0.3,
        }
    }
}

/// The particles that show the wind. A change of `count` or `trail_length`
/// reallocates their buffers.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Particles {
    /// Number of particles, at most 32768.
    pub count: u32,
    /// Points in each trail, 2–64.
    pub trail_length: u32,
    /// Time between a trail's points, in seconds.
    pub trail_interval: f32,
    /// Mean lifetime, in seconds.
    pub lifetime: f32,
    /// Time to fade in after spawning and out before dying, in seconds.
    pub fade: f32,
    /// Distance from the edge of the ground over which trails fade, in metres.
    pub edge_fade: f32,
    /// Highest spawn height above the ground, in metres.
    pub height: f32,
    /// Share of particles that skim the ground as blowing snow.
    pub skim_share: f32,
    /// Height above the ground at which they skim, in metres.
    pub skim_height: f32,
    /// How high they hop over snow, in metres; a third of it over ice.
    pub skim_hop: f32,
    /// Share of `skim_hop` that particles hop on the ice.
    pub ice_hop: f32,
}

impl Default for Particles {
    fn default() -> Self {
        Self {
            count: 4000,
            trail_length: 20,
            trail_interval: 0.065,
            lifetime: 7.0,
            fade: 1.0,
            edge_fade: 5.0,
            height: 8.0,
            skim_share: 0.12,
            skim_height: 0.15,
            skim_hop: 0.6,
            ice_hop: 1.0 / 3.0,
        }
    }
}

/// The trees' motion ([scenery](../docs/features/scenery.md#motion)): their
/// sway in the wind, the rustle a click gives them, and the snow that shakes off.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rustle {
    /// A click reaches the crowns this close to it across the screen, in metres.
    pub radius: f32,
    /// But never closer than this, in logical pixels, so a finger can hit them.
    pub min_radius: f32,
    /// Time a click's shake takes to die away, in seconds.
    pub time: f32,
    /// How far a treetop leans per m/s of wind, in metres.
    pub sway: f32,
    /// Time the lean takes to follow the wind, in seconds.
    pub sway_smoothing: f32,
    /// Most a treetop leans, in metres.
    pub max_sway: f32,
    /// Share by which a tree swings about its lean.
    pub bob: f32,
    /// How far a branch tip shivers at full strength, in metres.
    pub shake: f32,
    /// How often it shivers, per second.
    pub shake_hz: f32,
    /// Snow flecks a tree sheds at full strength.
    pub flecks: u32,
    /// Mean time a fleck lasts, in seconds.
    pub fleck_life: f32,
    /// A fleck's fall through the air, in m/s.
    pub fleck_fall: f32,
    /// Time a fleck takes to take up the wind, in seconds.
    pub fleck_drag: f32,
    /// How fast the trees swing about their lean, slowest and fastest, in radians per second.
    pub bob_hz: [f32; 2],
}

impl Default for Rustle {
    fn default() -> Self {
        Self {
            radius: 3.0,
            min_radius: 22.0,
            time: 1.5,
            sway: 0.05,
            sway_smoothing: 0.7,
            max_sway: 0.7,
            bob: 0.35,
            shake: 0.45,
            shake_hz: 1.2,
            flecks: 40,
            fleck_life: 2.5,
            fleck_fall: 1.4,
            fleck_drag: 0.6,
            bob_hz: [1.6, 2.5],
        }
    }
}

/// The ice motion ([ice](../docs/features/ice.md)): a damped wave equation
/// forced by the wind, and the cracks.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ice {
    /// Cells along each side of the heightfield, 32–512.
    pub resolution: u32,
    /// The fixed timestep of the simulation, in seconds.
    pub step: f32,
    /// Speed of the waves, in m/s; lowered if the timestep can't carry it.
    pub wave_speed: f32,
    /// Damping of the motion, per second.
    pub damping: f32,
    /// Damping of short ripples, in m²/s.
    pub viscosity: f32,
    /// Pull back toward flat, per second squared.
    pub stiffness: f32,
    /// Downward acceleration per unit of wind speed squared above its running mean, in 1/m.
    pub pressure: f32,
    /// Time over which that running mean follows the wind, in seconds.
    pub mean_time: f32,
    /// Drawn height per simulated height.
    pub exaggeration: f32,
    /// The drawn ice never moves further than this from flat, in metres.
    pub max_height: f32,
    /// How far the lines on the ice are drawn above it, in metres, so its own surface doesn't hide them.
    pub line_lift: f32,
    /// Shortest and longest time between natural cracks, in seconds. The
    /// first comes no sooner than the shortest after the run starts.
    pub crack_interval: [f32; 2],
    /// Downward speed a crack's start gives the ice (before the exaggeration), in m/s.
    pub crack_strength: f32,
    /// Radius of the ring a crack's start sends out, in metres.
    pub crack_radius: f32,
    /// A tip's kick as it sets off after a pause, as a share of `crack_strength`.
    pub tip_kick: f32,
    /// Time for a crack's flash to fade to 1/e, in seconds.
    pub flash_time: f32,
    /// Fewest and most legs of the burst around a crack's start.
    pub star_legs: [u32; 2],
    /// Shortest and longest leg of that burst, in metres.
    pub star_length: [f32; 2],
    /// Chance that a leg forks, 0–1.
    pub star_fork: f32,
    /// Chance of an arc between two neighbouring legs, 0–1.
    pub star_ring: f32,
    /// How fast the burst spreads from the centre, in m/s.
    pub star_speed: f32,
    /// A crack started this close to another branches from it, in metres.
    pub chain_radius: f32,
    /// Shortest and longest length of one arm of a crack, in metres.
    pub arm_length: [f32; 2],
    /// Speed of a crack's tip while it runs, in m/s.
    pub crack_speed: f32,
    /// Shortest and longest run of the tip between pauses, in metres.
    pub crack_burst: [f32; 2],
    /// Shortest and longest pause of the tip, in seconds.
    pub crack_pause: [f32; 2],
    /// Time a chain of cracks lasts after the last arm was added, in seconds.
    pub heal_time: f32,
    /// Time a chain takes to fade out as it refreezes, in seconds.
    pub refreeze_fade: f32,
    /// Arms on the ice before the oldest chain refreezes early.
    pub max_arms: u32,
    /// Length of the straight pieces a crack's arm is grown from, in metres.
    pub arm_step: f32,
    /// Length of the jagged pieces of a burst's legs, in metres.
    pub star_step: f32,
    /// The ring a tip kicks as it sets off, as a share of `crack_radius`.
    pub tip_ring: f32,
    /// Width of a kick's ring, as a share of its radius.
    pub ring_width: f32,
}

impl Default for Ice {
    fn default() -> Self {
        Self {
            resolution: 512,
            step: 1.0 / 120.0,
            wave_speed: 7.0,
            damping: 0.45,
            viscosity: 0.08,
            stiffness: 0.6,
            pressure: 0.0012,
            mean_time: 8.0,
            exaggeration: 12.0,
            max_height: 1.5,
            line_lift: 0.08,
            crack_interval: [60.0, 180.0],
            crack_strength: 0.5,
            crack_radius: 2.0,
            tip_kick: 0.4,
            flash_time: 0.9,
            star_legs: [4, 7],
            star_length: [0.8, 3.0],
            star_fork: 0.4,
            star_ring: 0.45,
            star_speed: 9.0,
            chain_radius: 2.0,
            arm_length: [5.0, 10.0],
            crack_speed: 20.0,
            crack_burst: [1.0, 3.0],
            crack_pause: [0.1, 0.6],
            heal_time: 180.0,
            refreeze_fade: 8.0,
            max_arms: 40,
            arm_step: 0.9,
            star_step: 0.45,
            tip_ring: 0.6,
            ring_width: 0.5,
        }
    }
}

/// The tilt of the tripod and its level
/// ([instrument](../docs/features/instrument.md#from-ice-to-tilt)).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tripod {
    /// Tripod tilt per tilt of the ice under its feet. Above 1 the feet leave
    /// the ice slightly.
    pub wobble_exaggeration: f32,
    /// Natural frequency of the tilt's spring, in Hz.
    pub frequency: f32,
    /// Its damping ratio: below 1 it overshoots.
    pub damping: f32,
    /// How far the spirit bubble moves per degree of pitch, as a share of the
    /// telescope's length.
    pub bubble_travel: f32,
}

impl Default for Tripod {
    fn default() -> Self {
        Self {
            wobble_exaggeration: 0.75,
            frequency: 1.4,
            damping: 0.45,
            bubble_travel: 0.1,
        }
    }
}

/// The beam's aim ([beam](../docs/features/beam.md)).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Beam {
    /// The forbidden radius around the aim mark, in its radii (1–2). 0, the
    /// default, turns it off: the beam moves freely and can hit the mark.
    pub forbidden_factor: f32,
    /// The soft cap: the beam never rises this far above its nominal aim, in
    /// degrees.
    pub up_limit: f32,
    /// How fast the never-hit push turns after the miss, in radians per second
    /// for a miss on the forbidden circle.
    pub push_rate: f32,
}

impl Default for Beam {
    fn default() -> Self {
        Self {
            forbidden_factor: 0.0,
            up_limit: 3.5,
            push_rate: 4.0,
        }
    }
}

/// The sound ([audio](../docs/features/audio.md)). All `f32` and `u32`, with
/// no padding: it crosses to the audio callback word by word.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Pod, Zeroable)]
#[serde(default, deny_unknown_fields)]
pub struct Audio {
    /// The web's audio buffer, in frames: larger clicks less and lags more.
    /// The desktop uses the device's own.
    pub web_buffer_frames: u32,
    /// Most ice groans at once, up to 8.
    pub max_groans: u32,
    /// Gain of the whole mix.
    pub master: f32,
    pub wind_gain: f32,
    pub ice_gain: f32,
    /// Wind speed at the tripod that plays at the wind's full level, in m/s.
    pub wind_reference: f32,
    /// Level the wind keeps in a lull, as a share of its full level, 0–1.
    pub wind_floor: f32,
    /// How steeply the wind's level rises with its speed, above that floor.
    pub wind_exponent: f32,
    /// The wind's low-pass cutoff in still air and at the reference speed, Hz.
    pub wind_cutoff: [f32; 2],
    /// Level of the whistle above the wind.
    pub wind_whistle: f32,
    /// Time constant of the wind's changes, in seconds.
    pub wind_smoothing: f32,
    /// Distance from the tripod at which a crack is half as loud, in metres.
    pub groan_near: f32,
    /// Time a groan takes to die away after its peak, in seconds.
    pub groan_decay: f32,
    /// How long the ice groans before a natural crack breaks, in seconds.
    pub groan_lead: f32,
    /// Share of all groans that hold, with no crack, 0–0.9.
    pub groan_hold: f32,
    /// How far a crack at the screen's edge is panned, 0–1.
    pub groan_pan: f32,
    /// Pitch the groan's thump falls to, in Hz.
    pub boom_hz: f32,
    /// The creak's sweep, from and to, in Hz.
    pub creak_hz: [f32; 2],
    /// The crackle's gain, within the ice's.
    pub crackle_gain: f32,
    /// The pitches its clicks are spread over, from and to, in Hz.
    pub crackle_band: [f32; 2],
    /// Clicks a second while a tip runs, and while it pauses.
    pub crackle_density: [f32; 2],
    /// Times a click takes to die away, shortest and longest, in seconds.
    pub crackle_click_time: [f32; 2],
    /// How narrowly each click rings at its pitch.
    pub crackle_q: f32,
    /// Level of the low knock under a snap, against the snap.
    pub crackle_body: f32,
    /// The knock's pitches, from and to, in Hz.
    pub crackle_body_hz: [f32; 2],
    /// Time the knock takes to die away, in seconds.
    pub crackle_body_time: f32,
    /// Level of the crackle's echo over the lake.
    pub crackle_echo: f32,
    /// Time that echo takes to die away, in seconds.
    pub crackle_echo_time: f32,
    /// Level of a click while a tip runs.
    pub crackle_click: f32,
    /// Level of a click while a tip pauses.
    pub crackle_pause: f32,
    /// Level of the snap that opens each run.
    pub crackle_snap: f32,
    /// Time the snap takes to die away, in seconds.
    pub crackle_snap_time: f32,
    /// Least time the running clicks play after a snap, in seconds: a short run
    /// may end between two of the web's buffers.
    pub crackle_min_run: f32,
    /// Clicks a second, for each leg, while a new crack's burst spreads.
    pub crackle_shower_density: f32,
    /// Level of those clicks.
    pub crackle_shower_level: f32,
    /// Time constant of the M key's fade, in seconds.
    pub mute_fade: f32,
    /// Fade in from the start, in seconds.
    pub fade_in: f32,
    /// The gain of the trees' rustling.
    pub rustle_gain: f32,
    /// Level of a click's rustle.
    pub rustle_click: f32,
    /// Level of the rustling that follows the wind, at its reference speed.
    pub rustle_bed: f32,
    /// The pitches of the leaves, from and to, in Hz.
    pub rustle_band: [f32; 2],
    /// Leaves and twigs heard a second in a full rustle.
    pub rustle_density: f32,
    /// Time a click's rustle takes to die away, in seconds.
    pub rustle_decay: f32,
    /// Distance from the tripod at which a rustle is half as loud, in metres.
    pub rustle_near: f32,
    /// Resonance of the wind's low-pass.
    pub wind_q: f32,
    /// The whistle's pitch, over the wind's cutoff.
    pub wind_whistle_ratio: f32,
    /// How narrowly the whistle rings.
    pub wind_whistle_q: f32,
    /// How far each groan's pitch varies, as a share either way.
    pub groan_spread: f32,
    /// Level of the thump under a breaking groan.
    pub boom_gain: f32,
    /// How fast the thump's pitch falls from an octave up, per second.
    pub boom_drop: f32,
    /// Level of the creak.
    pub creak_gain: f32,
    /// How narrowly the creak rings.
    pub creak_q: f32,
    /// Noise that roughens the creak's pulses.
    pub creak_noise: f32,
    /// How narrowly a snap rings.
    pub crackle_snap_q: f32,
    /// How narrowly the knock under a snap rings.
    pub crackle_body_q: f32,
    /// Share of the highs each echo keeps, 0–1.
    pub crackle_echo_damping: f32,
    /// Time a click's rustle takes to rise, in seconds.
    pub rustle_attack: f32,
    /// Share of a rustle's clicks that are a branch knocking.
    pub twig_share: f32,
    /// The branches' pitches, from and to, in Hz.
    pub twig_hz: [f32; 2],
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            web_buffer_frames: 4096,
            max_groans: 4,
            master: 0.8,
            wind_gain: 0.8,
            ice_gain: 0.8,
            wind_reference: 9.0,
            wind_floor: 0.35,
            wind_exponent: 1.2,
            wind_cutoff: [150.0, 900.0],
            wind_whistle: 0.12,
            wind_smoothing: 0.6,
            groan_near: 18.0,
            groan_decay: 0.5,
            groan_lead: 2.0,
            groan_hold: 0.25,
            groan_pan: 0.85,
            boom_hz: 55.0,
            creak_hz: [650.0, 160.0],
            crackle_gain: 1.0,
            crackle_band: [1500.0, 14_000.0],
            crackle_density: [60.0, 14.0],
            crackle_click_time: [0.006, 0.07],
            crackle_q: 2.5,
            crackle_click: 0.6,
            crackle_pause: 0.3,
            crackle_snap: 1.6,
            crackle_snap_time: 0.04,
            crackle_body: 1.0,
            crackle_body_hz: [300.0, 1200.0],
            crackle_body_time: 0.14,
            crackle_echo: 0.5,
            crackle_echo_time: 0.8,
            crackle_min_run: 0.05,
            crackle_shower_density: 100.0,
            crackle_shower_level: 0.6,
            mute_fade: 0.015,
            fade_in: 1.5,
            rustle_gain: 1.0,
            rustle_click: 3.0,
            rustle_bed: 0.12,
            rustle_band: [1800.0, 9000.0],
            rustle_density: 260.0,
            rustle_decay: 1.6,
            rustle_near: 45.0,
            wind_q: 0.8,
            wind_whistle_ratio: 2.3,
            wind_whistle_q: 7.0,
            groan_spread: 0.25,
            boom_gain: 1.6,
            boom_drop: 12.0,
            creak_gain: 2.5,
            creak_q: 14.0,
            creak_noise: 0.6,
            crackle_snap_q: 0.5,
            crackle_body_q: 9.0,
            crackle_echo_damping: 0.6,
            rustle_attack: 0.06,
            twig_share: 0.03,
            twig_hz: [350.0, 900.0],
        }
    }
}

/// Physics and layout knobs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Params {
    pub layout: Layout,
    pub wind: Wind,
    pub stir: Stir,
    pub particles: Particles,
    pub ice: Ice,
    pub tripod: Tripod,
    pub beam: Beam,
    pub rustle: Rustle,
    pub audio: Audio,
    /// Fixes the wind's randomness, so a run can be repeated. `None`: every
    /// run is different. On the web, `?seed=` overrides it (decisions: Q16).
    pub seed: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_override_changes_only_the_fields_it_sets() {
        let text = "(palette: (exposure: 2.0, bloom: (levels: 3), lines: (ice: (width: 4.0))))";
        let t = Tunables::from_ron(text).unwrap();

        let mut expected = Tunables::default();
        expected.palette.exposure = 2.0;
        expected.palette.bloom.levels = 3;
        expected.palette.lines.ice.width = 4.0;
        assert_eq!(t, expected);
    }

    #[test]
    fn empty_file_gives_defaults() {
        assert_eq!(Tunables::from_ron("").unwrap(), Tunables::default());
        assert_eq!(Tunables::from_ron("()").unwrap(), Tunables::default());
    }

    #[test]
    fn typos_are_errors() {
        assert!(Tunables::from_ron("(palette: (exposur: 2.0))").is_err());
        assert!(Tunables::from_ron("(palette: (exposure: ").is_err());
    }

    #[test]
    fn defaults_round_trip() {
        let text = ron::ser::to_string_pretty(&Tunables::default(), Default::default()).unwrap();
        assert_eq!(Tunables::from_ron(&text).unwrap(), Tunables::default());
    }
}

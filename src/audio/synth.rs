//! The sound itself ([audio](../../docs/features/audio.md)): the wind, ice and
//! tree voices and the mix, one sample at a time. It knows nothing of the output
//! stream, so tests render it into a buffer. Nothing here allocates after
//! `Synth::new`.

use std::f32::consts::{FRAC_PI_4, TAU};

use super::MAX_TIPS;
use crate::params::Audio;

/// Groan voices there is room for; `Audio::max_groans` uses at most these.
pub const GROAN_VOICES: usize = 8;
// What sets the character of a sound is in `params::Audio`. The numbers left in
// this file are capacities, the shapes of the random distributions (how sizes,
// lengths and levels are spread, and the balance between them), and what keeps
// the output clean.

/// Samples between updates of the filter coefficients.
const CONTROL_INTERVAL: u32 = 16;
/// Voices for snaps of their own, beside the growing arms'.
const LONE_VOICES: usize = 2;
/// Time constant with which a crackle's pan and level follow its tip, s.
const GLIDE: f32 = 0.02;
/// Above this the limiter bends; below it the mix is untouched. Part of the
/// limiter's curve, not of the sound.
const KNEE: f32 = 0.7;

/// Rustles of clicked trees at once; another takes the quietest's place.
const RUSTLE_VOICES: usize = 3;

/// A one-off sound of the ice or the trees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StrikeKind {
    /// A groan that swells over `groan_lead`, then booms if the ice breaks.
    Groan { breaks: bool },
    /// One snap, for a click that grew no arm.
    Snap,
    /// Leaves and branches of clicked trees, dying away.
    Rustle,
}

/// A one-off sound, as the ear gets it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strike {
    pub kind: StrikeKind,
    /// Across the screen: -1 is the left edge, 1 the right.
    pub pan: f32,
    /// From the tripod, in metres.
    pub distance: f32,
    /// 1 is an ordinary crack.
    pub strength: f32,
}

/// A growing arm, as the ear gets it each frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tip {
    /// The arm's own; 0 is an empty slot.
    pub id: u32,
    pub pan: f32,
    pub distance: f32,
    /// m/s; 0 while the tip pauses.
    pub speed: f32,
    /// Legs of the burst at the arm's start, and how long it spreads, s.
    pub legs: u32,
    pub spread: f32,
    /// Runs the tip has set off on, so none is missed between two buffers.
    pub runs: u32,
}

/// Time constant of the leaves' swell, s.
const FLUTTER: f32 = 0.05;

/// The factors that follow from the settings and the sample rate, worked out as
/// the settings arrive so that no sample has to.
#[derive(Clone, Copy)]
struct Factors {
    /// `Smoother` factors: the wind's speed, the mute fade, the leaves' swell.
    wind: f32,
    mute: f32,
    flutter: f32,
    /// A snap's decay a sample.
    snap: f32,
}

impl Factors {
    fn new(s: &Audio, rate: f32) -> Self {
        Self {
            wind: follow(s.wind_smoothing, rate),
            mute: follow(s.mute_fade, rate),
            flutter: follow(FLUTTER, rate),
            snap: fall(s.crackle_snap_time, rate),
        }
    }
}

/// Left and right gains of an ice sound: equal power, falling with distance.
fn placed(pan: f32, distance: f32, strength: f32, s: &Audio) -> [f32; 2] {
    let near = s.groan_near.max(0.1);
    let loudness = strength.clamp(0.0, 2.0) * near / (near + distance.max(0.0));
    let angle = (pan.clamp(-1.0, 1.0) * s.groan_pan.clamp(0.0, 1.0) + 1.0) * FRAC_PI_4;
    [angle.cos() * loudness, angle.sin() * loudness]
}

/// The factor a sample that brings a level to 1/1000 over `seconds`.
fn fall(seconds: f32, rate: f32) -> f32 {
    1e-3f32.powf(1.0 / (seconds * rate).max(1.0))
}

/// Below this a decaying level is silence (-300 dB). It is set to zero there,
/// before it can become a denormal, which some processors compute very slowly.
const SILENT: f32 = 1e-15;

fn flush(x: f32) -> f32 {
    if x.abs() < SILENT { 0.0 } else { x }
}

/// White noise in [-1, 1] (xorshift).
struct Noise(u32);

impl Noise {
    fn new(seed: u32) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9) | 1)
    }

    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 23) as f32 - 1.0
    }
}

/// A second-order filter, in transposed direct form II.
#[derive(Clone, Copy, Default)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Biquad {
    fn design(&mut self, hz: f32, q: f32, rate: f32, b: impl Fn(f32, f32) -> [f32; 3]) {
        let w = TAU * hz.clamp(10.0, rate * 0.45) / rate;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * q.clamp(0.05, 100.0));
        let a0 = 1.0 + alpha;
        self.b = b(cos, alpha).map(|v| v / a0);
        self.a = [-2.0 * cos / a0, (1.0 - alpha) / a0];
    }

    fn low_pass(&mut self, hz: f32, q: f32, rate: f32) {
        self.design(hz, q, rate, |cos, _| [(1.0 - cos) * 0.5, 1.0 - cos, (1.0 - cos) * 0.5]);
    }

    /// 0 dB at the centre frequency.
    fn band_pass(&mut self, hz: f32, q: f32, rate: f32) {
        self.design(hz, q, rate, |_, alpha| [alpha, 0.0, -alpha]);
    }

    fn next(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = flush(self.b[1] * x - self.a[0] * y + self.z[1]);
        self.z[1] = flush(self.b[2] * x - self.a[1] * y);
        y
    }
}

/// A one-pole smoother: follows its input with a time constant.
#[derive(Clone, Copy, Default)]
struct Smoother {
    value: f32,
}

/// The share of the way to its target a `Smoother` goes each sample, for a time
/// constant of `seconds`.
fn follow(seconds: f32, rate: f32) -> f32 {
    1.0 - (-1.0 / (seconds.max(1e-4) * rate)).exp()
}

impl Smoother {
    /// `k` is from `follow`.
    fn next(&mut self, target: f32, k: f32) -> f32 {
        self.value = flush(self.value + (target - self.value) * k);
        self.value
    }
}

/// A linear attack, then an exponential decay to 1/1000 over `decay`.
#[derive(Clone, Copy, Default)]
struct Envelope {
    value: f32,
    rise: f32,
    fall: f32,
    falling: bool,
}

impl Envelope {
    fn new(attack: f32, decay: f32, rate: f32) -> Self {
        Self {
            value: 0.0,
            rise: 1.0 / (attack * rate).max(1.0),
            fall: fall(decay, rate),
            falling: false,
        }
    }

    fn next(&mut self) -> f32 {
        if self.falling {
            self.value *= self.fall;
        } else {
            self.value = (self.value + self.rise).min(1.0);
            self.falling = self.value >= 1.0;
        }
        self.value
    }

    fn is_done(&self) -> bool {
        self.falling && self.value < 1e-3
    }
}

/// Noise through a low-pass whose cutoff and level follow the wind, with a
/// faint whistle above it. Left and right have their own noise, for width.
struct WindVoice {
    noise: [Noise; 2],
    body: [Biquad; 2],
    whistle: [Biquad; 2],
    /// The wind over its reference speed, smoothed.
    speed: Smoother,
    /// The level at that speed, as of the last retune.
    level: f32,
}

impl WindVoice {
    fn new(seed: u32) -> Self {
        Self {
            noise: [Noise::new(seed), Noise::new(seed ^ 0x5555_5555)],
            body: Default::default(),
            whistle: Default::default(),
            speed: Smoother::default(),
            level: 0.0,
        }
    }

    fn next(&mut self, wind: f32, s: &Audio, f: Factors, rate: f32, retune: bool) -> [f32; 2] {
        let target = (wind / s.wind_reference.max(0.1)).clamp(0.0, 2.5);
        let x = self.speed.next(target, f.wind);
        if retune {
            let cutoff = s.wind_cutoff[0] + (s.wind_cutoff[1] - s.wind_cutoff[0]) * x;
            for (body, whistle) in self.body.iter_mut().zip(&mut self.whistle) {
                body.low_pass(cutoff, s.wind_q, rate);
                whistle.band_pass(cutoff * s.wind_whistle_ratio, s.wind_whistle_q, rate);
            }
            let floor = s.wind_floor.clamp(0.0, 1.0);
            self.level = floor + (1.0 - floor) * x.powf(s.wind_exponent.max(0.0));
        }
        let whistle = s.wind_whistle * x;
        std::array::from_fn(|i| {
            let n = self.noise[i].next();
            (self.body[i].next(n) + self.whistle[i].next(n) * whistle) * self.level
        })
    }
}

/// One groan: a creak that swells and sweeps down through a resonance, and, if
/// the ice breaks, a low thump at its peak.
struct Groan {
    breaks: bool,
    thump: Envelope,
    creak: f32,
    /// How far above `boom_hz` the thump still is, and its decay a sample.
    bend: f32,
    bend_fall: f32,
    /// The creak's decay a sample, after the peak.
    creak_fall: f32,
    filter: Biquad,
    noise: Noise,
    /// Phase of the thump and of the creak's stick-slip pulses, in turns.
    phase: [f32; 2],
    /// Samples since it began, and until its peak.
    age: u32,
    lead: u32,
    decay: f32,
    /// This crack's own pitch, around 1.
    pitch: f32,
    /// Left and right gains.
    gain: [f32; 2],
}

impl Groan {
    fn new(breaks: bool, strike: Strike, s: &Audio, rate: f32, seed: u32) -> Self {
        let mut noise = Noise::new(seed);
        let pitch = 1.0 + s.groan_spread.clamp(0.0, 0.9) * noise.next();
        let decay = (s.groan_decay * (1.0 + 0.3 * noise.next())).clamp(0.1, 8.0);
        Self {
            breaks,
            thump: Envelope::new(0.004, decay, rate),
            creak: 0.0,
            bend: 1.0,
            bend_fall: (-s.boom_drop.max(0.0) / rate).exp(),
            creak_fall: fall(decay, rate),
            filter: Biquad::default(),
            noise,
            phase: [0.0; 2],
            age: 0,
            lead: (s.groan_lead.clamp(0.0, 30.0) * rate).round() as u32,
            decay,
            pitch,
            gain: placed(strike.pan, strike.distance, strike.strength, s),
        }
    }

    /// `duck`, 0–1, holds the thump down under a snap.
    fn next(&mut self, s: &Audio, rate: f32, retune: bool, duck: f32) -> [f32; 2] {
        self.age = self.age.saturating_add(1);
        let thump = if self.breaks && self.age > self.lead {
            // The thump drops an octave as it dies.
            self.bend *= self.bend_fall;
            let hz = s.boom_hz * self.pitch * (1.0 + self.bend);
            self.phase[0] = (self.phase[0] + hz / rate).fract();
            (self.phase[0] * TAU).sin() * self.thump.next() * (1.0 - duck)
        } else {
            0.0
        };

        self.creak = if self.age <= self.lead {
            (self.age as f32 / self.lead as f32).powi(2)
        } else if self.lead == 0 && self.age == 1 {
            1.0
        } else {
            self.creak * self.creak_fall
        };
        // The sweep stays per sample: held between retunes it would shift the pulses.
        let t = (self.age as f32 / (self.lead as f32 + self.decay * rate)).min(1.0);
        let [from, to] = s.creak_hz.map(|hz| hz.max(20.0) * self.pitch);
        let hz = from * (to / from).powf(t.sqrt());
        if retune {
            self.filter.band_pass(hz, s.creak_q, rate);
        }
        // Stick-slip pulses that slow as the sweep falls, roughened by noise.
        self.phase[1] = (self.phase[1] + hz * 0.25 / rate).fract();
        let pulse = if self.phase[1] < 0.08 { 1.0 } else { 0.0 };
        let creak = self.filter.next(pulse * 2.0 + self.noise.next() * s.creak_noise) * self.creak * s.creak_gain;

        let out = thump * s.boom_gain + creak;
        self.gain.map(|g| out * g)
    }

    fn is_done(&self) -> bool {
        self.age > self.lead && self.creak < 1e-3 && (!self.breaks || self.thump.is_done())
    }
}

/// Clicks of one crackle voice that ring at once.
const GRAINS: usize = 6;

/// One click: a burst of noise through its own resonance, dying away.
#[derive(Clone, Copy, Default)]
struct Grain {
    filter: Biquad,
    level: f32,
    fall: f32,
}

impl Grain {
    fn start(&mut self, level: f32, hz: f32, q: f32, seconds: f32, rate: f32) {
        self.filter.band_pass(hz, q.clamp(0.3, 30.0), rate);
        self.level = level;
        self.fall = fall(seconds.clamp(1e-4, 2.0), rate);
    }

    fn next(&mut self, noise: f32) -> f32 {
        let out = self.filter.next(noise * self.level);
        self.level = flush(self.level * self.fall);
        out
    }
}

/// The crackle of one growing arm: clicks, each with its own pitch and length,
/// and a low knock under each snap.
struct Crackle {
    /// The arm and run it follows.
    id: u32,
    runs: u32,
    grains: [Grain; GRAINS],
    /// The grain the next click takes.
    at: usize,
    /// The snap: its broad burst, and the knock under it.
    crack: Grain,
    body: Grain,
    noise: Noise,
    /// The snap's level, dying away, for the thump to duck under.
    snap: f32,
    /// Samples left of the burst's shower, and of a run's least length.
    shower: u32,
    run: u32,
    legs: u32,
    running: bool,
    /// Left and right gains, and where they are heading.
    gain: [f32; 2],
    target: [f32; 2],
}

/// A pitch from `[from, to]`, as many in each octave.
fn pick([from, to]: [f32; 2], unit: f32) -> f32 {
    let from = from.max(20.0);
    from * (to.max(20.0) / from).powf(unit)
}

impl Crackle {
    fn new(seed: u32) -> Self {
        Self {
            id: 0,
            runs: 0,
            grains: Default::default(),
            at: 0,
            crack: Grain::default(),
            body: Grain::default(),
            noise: Noise::new(seed),
            snap: 0.0,
            shower: 0,
            run: 0,
            legs: 0,
            running: false,
            gain: [0.0; 2],
            target: [0.0; 2],
        }
    }

    /// In [0, 1].
    fn unit(&mut self) -> f32 {
        0.5 * (self.noise.next() + 1.0)
    }

    fn snap(&mut self, s: &Audio, rate: f32) {
        // No two snaps as loud.
        let level = s.crackle_snap.clamp(0.0, 4.0) * (0.4 + 0.6 * self.unit());
        let hz = pick(s.crackle_band, 0.6 + 0.3 * self.unit());
        self.crack.start(level, hz, s.crackle_snap_q, s.crackle_snap_time, rate);
        let hz = pick(s.crackle_body_hz, self.unit());
        self.body.start(level * s.crackle_body.clamp(0.0, 8.0), hz, s.crackle_body_q, s.crackle_body_time, rate);
        self.snap = level;
        self.run = (s.crackle_min_run.clamp(0.0, 1.0) * rate) as u32;
    }

    fn follow(&mut self, tip: Tip, s: &Audio, rate: f32) {
        if tip.id == 0 {
            // Fully grown: what is ringing dies away, and nothing more starts.
            (self.id, self.shower, self.run, self.running) = (0, 0, 0, false);
            return;
        }
        self.target = placed(tip.pan, tip.distance, 1.0, s);
        self.running = tip.speed > 0.0;
        if tip.id != self.id {
            self.gain = self.target;
            self.legs = tip.legs.min(16);
            self.shower = (tip.spread.clamp(0.0, 2.0) * rate) as u32;
            self.snap(s, rate);
        } else if tip.runs != self.runs {
            self.snap(s, rate);
        }
        (self.id, self.runs) = (tip.id, tip.runs);
    }

    fn next(&mut self, s: &Audio, f: Factors, rate: f32) -> [f32; 2] {
        // Clicks come at random, at the rate and level of the moment.
        let (density, level) = if self.id == 0 {
            (0.0, 0.0)
        } else if self.shower > 0 {
            (s.crackle_shower_density * self.legs as f32, s.crackle_shower_level)
        } else if self.running || self.run > 0 {
            (s.crackle_density[0], s.crackle_click)
        } else {
            (s.crackle_density[1], s.crackle_pause)
        };
        self.shower = self.shower.saturating_sub(1);
        self.run = self.run.saturating_sub(1);
        if self.unit() < density / rate {
            // Mostly small ones, now and then a big one.
            let size = 0.08 + 2.2 * self.unit().powi(4);
            let hz = pick(s.crackle_band, self.unit());
            let [short, long] = s.crackle_click_time;
            let seconds = short + (long - short) * self.unit().powi(2);
            self.at = (self.at + 1) % GRAINS;
            self.grains[self.at].start(level.clamp(0.0, 4.0) * size, hz, s.crackle_q, seconds, rate);
        }
        let noise = self.noise.next();
        let clicks: f32 = self.grains.iter_mut().map(|g| g.next(noise)).sum();
        // The knock rings narrow, so it needs more drive to be heard.
        let out = clicks + self.crack.next(noise) + self.body.next(noise) * 3.0;
        self.snap = flush(self.snap * f.snap);

        let k = 1.0 / (GLIDE * rate);
        for (gain, target) in self.gain.iter_mut().zip(self.target) {
            *gain += (target - *gain) * k;
        }
        self.gain.map(|g| out * g)
    }
}

/// Leaves and twigs brushing: a stream of tiny clicks, now and then a lower
/// knock of a branch, over a hiss that swells and sinks.
struct Leaves {
    grains: [Grain; GRAINS],
    at: usize,
    hiss: Biquad,
    /// How loud the hiss is now, and where it is heading.
    flutter: Smoother,
    heading: f32,
    noise: Noise,
}

impl Leaves {
    fn new(seed: u32) -> Self {
        Self {
            grains: Default::default(),
            at: 0,
            hiss: Biquad::default(),
            flutter: Smoother::default(),
            heading: 0.5,
            noise: Noise::new(seed),
        }
    }

    fn unit(&mut self) -> f32 {
        0.5 * (self.noise.next() + 1.0)
    }

    /// `level` is how hard the trees are brushed, about 0–1.
    fn next(&mut self, level: f32, s: &Audio, f: Factors, rate: f32, retune: bool) -> f32 {
        let level = level.clamp(0.0, 4.0);
        if retune {
            let [from, to] = s.rustle_band;
            self.hiss.band_pass((from.max(20.0) * to.max(20.0)).sqrt(), 0.7, rate);
        }
        // Gusts through the branches, about ten a second.
        if self.unit() < 10.0 / rate {
            self.heading = self.unit();
        }
        if self.unit() < s.rustle_density.max(0.0) * level.sqrt() / rate {
            let twig = self.unit() < s.twig_share;
            let size = level * (0.2 + 1.4 * self.unit().powi(3));
            let (hz, q, seconds, gain) = if twig {
                (pick(s.twig_hz, self.unit()), 6.0, 0.05, 2.5)
            } else {
                (pick(s.rustle_band, self.unit()), 1.5, 0.004 + 0.02 * self.unit(), 0.5)
            };
            self.at = (self.at + 1) % GRAINS;
            self.grains[self.at].start(size * gain, hz, q, seconds, rate);
        }
        let noise = self.noise.next();
        let clicks: f32 = self.grains.iter_mut().map(|g| g.next(noise)).sum();
        let swell = self.flutter.next(self.heading, f.flutter);
        clicks + self.hiss.next(noise) * level * (0.2 + 0.8 * swell)
    }
}

/// The rustle of one click.
struct Burst {
    leaves: Leaves,
    envelope: Envelope,
    /// Left and right gains.
    gain: [f32; 2],
}

/// The delays of the echo's combs, left and right, in seconds.
const COMBS: [[f32; 4]; 2] = [[0.0297, 0.0371, 0.0411, 0.0437], [0.0309, 0.0359, 0.0421, 0.0449]];

/// The crackle ringing out over the lake: damped feedback combs on each side.
struct Echo {
    lines: [[Vec<f32>; 4]; 2],
    at: [[usize; 4]; 2],
    damped: [[f32; 4]; 2],
    /// Each comb's feedback, from `tune`.
    back: [[f32; 4]; 2],
}

impl Echo {
    fn new(rate: f32) -> Self {
        Self {
            lines: COMBS.map(|side| side.map(|seconds| vec![0.0; (seconds * rate).max(1.0) as usize])),
            at: Default::default(),
            damped: Default::default(),
            back: Default::default(),
        }
    }

    /// Set the feedback so the echo dies to 1/1000 over `seconds`.
    fn tune(&mut self, seconds: f32, rate: f32) {
        let fall = fall(seconds.clamp(0.05, 5.0), rate);
        for (back, lines) in self.back.iter_mut().zip(&self.lines) {
            *back = std::array::from_fn(|i| fall.powf(lines[i].len() as f32));
        }
    }

    /// The echo of `dry`, without it.
    fn next(&mut self, dry: [f32; 2], damping: f32) -> [f32; 2] {
        std::array::from_fn(|side| {
            let mut sum = 0.0;
            for i in 0..4 {
                let line = &mut self.lines[side][i];
                let at = &mut self.at[side][i];
                let out = line[*at];
                self.damped[side][i] = flush(self.damped[side][i] + (out - self.damped[side][i]) * damping);
                line[*at] = flush(dry[side] + self.damped[side][i] * self.back[side][i]);
                *at = (*at + 1) % line.len();
                sum += out;
            }
            sum * 0.25
        })
    }
}

/// Leaves `|x| <= KNEE` alone and bends the rest so it never passes 1.
fn limit(x: f32) -> f32 {
    let over = x.abs() - KNEE;
    if over <= 0.0 {
        x
    } else {
        (KNEE + (1.0 - KNEE) * (over / (1.0 - KNEE)).tanh()).copysign(x)
    }
}

pub struct Synth {
    rate: f32,
    settings: Audio,
    factors: Factors,
    wind_speed: f32,
    muted: bool,
    wind: WindVoice,
    groans: [Option<Groan>; GROAN_VOICES],
    /// One for each tip slot, then those for lone snaps.
    crackles: [Crackle; MAX_TIPS + LONE_VOICES],
    echo: Echo,
    /// The rustling the wind keeps up, left and right.
    bed: [Leaves; 2],
    bursts: [Option<Burst>; RUSTLE_VOICES],
    /// The mute fade.
    open: Smoother,
    /// The fade in from the start, 0–1.
    started: f32,
    samples: u32,
    /// Seeds each groan.
    strikes: u32,
}

impl Synth {
    pub fn new(sample_rate: u32, settings: Audio, seed: u32) -> Self {
        let rate = sample_rate.max(1) as f32;
        let mut echo = Echo::new(rate);
        echo.tune(settings.crackle_echo_time, rate);
        Self {
            rate,
            settings,
            factors: Factors::new(&settings, rate),
            wind_speed: 0.0,
            muted: false,
            wind: WindVoice::new(seed),
            groans: Default::default(),
            crackles: std::array::from_fn(|i| Crackle::new(seed.wrapping_add(i as u32 + 1))),
            echo,
            bed: [Leaves::new(seed ^ 0x1234_0001), Leaves::new(seed ^ 0x4321_0002)],
            bursts: Default::default(),
            open: Smoother { value: 1.0 },
            started: 0.0,
            samples: 0,
            strikes: seed,
        }
    }

    /// The latest from the sim: the settings, the wind speed at the tripod in
    /// m/s, and whether M has muted the sound.
    pub fn set(&mut self, settings: Audio, wind_speed: f32, muted: bool) {
        self.settings = settings;
        self.factors = Factors::new(&settings, self.rate);
        self.echo.tune(settings.crackle_echo_time, self.rate);
        self.wind_speed = if wind_speed.is_finite() { wind_speed.max(0.0) } else { 0.0 };
        self.muted = muted;
    }

    /// Start a groan, unless as many are playing as may, a lone snap or a rustle.
    pub fn strike(&mut self, strike: Strike) {
        self.strikes = self.strikes.wrapping_add(1);
        if strike.kind == StrikeKind::Rustle {
            self.rustle(strike);
            return;
        }
        let StrikeKind::Groan { breaks } = strike.kind else {
            // The voice that has rung down furthest.
            let lone = self.crackles[MAX_TIPS..].iter_mut().min_by(|a, b| a.snap.total_cmp(&b.snap));
            if let Some(voice) = lone {
                voice.target = placed(strike.pan, strike.distance, strike.strength, &self.settings);
                voice.gain = voice.target;
                voice.snap(&self.settings, self.rate);
            }
            return;
        };
        let most = (self.settings.max_groans as usize).min(GROAN_VOICES);
        if self.groans.iter().flatten().count() >= most {
            return;
        }
        if let Some(slot) = self.groans.iter_mut().find(|g| g.is_none()) {
            *slot = Some(Groan::new(breaks, strike, &self.settings, self.rate, self.strikes));
        }
    }

    fn rustle(&mut self, strike: Strike) {
        let s = &self.settings;
        let near = Audio { groan_near: s.rustle_near, ..*s };
        let burst = Burst {
            leaves: Leaves::new(self.strikes),
            envelope: Envelope::new(s.rustle_attack.max(0.0), s.rustle_decay.clamp(0.1, 8.0), self.rate),
            gain: placed(strike.pan, strike.distance, strike.strength, &near),
        };
        // A free voice, or else the one that has died down furthest.
        let level = |b: &Option<Burst>| b.as_ref().map_or(-1.0, |b| b.envelope.value);
        if let Some(slot) = self.bursts.iter_mut().min_by(|a, b| level(a).total_cmp(&level(b))) {
            *slot = Some(burst);
        }
    }

    /// The latest of tip slot `i`.
    pub fn tip(&mut self, i: usize, tip: Tip) {
        if let Some(voice) = self.crackles[..MAX_TIPS].get_mut(i) {
            voice.follow(tip, &self.settings, self.rate);
        }
    }

    /// The next stereo sample, within [-1, 1].
    pub fn next_sample(&mut self) -> [f32; 2] {
        let retune = self.samples.is_multiple_of(CONTROL_INTERVAL);
        self.samples = self.samples.wrapping_add(1);
        let s = &self.settings;
        let f = self.factors;

        let mut out = self
            .wind
            .next(self.wind_speed, s, f, self.rate, retune)
            .map(|x| x * s.wind_gain);
        let crackle = s.ice_gain * s.crackle_gain;
        // How loud the loudest snap is now, of a full one.
        let mut duck = 0.0f32;
        let mut dry = [0.0; 2];
        for voice in &mut self.crackles {
            duck = duck.max(voice.snap / s.crackle_snap.max(1e-3));
            let [left, right] = voice.next(s, f, self.rate);
            dry[0] += left * crackle;
            dry[1] += right * crackle;
        }
        let echo = self.echo.next(dry, s.crackle_echo_damping.clamp(0.0, 1.0));
        for i in 0..2 {
            out[i] += dry[i] + echo[i] * s.crackle_echo.clamp(0.0, 4.0);
        }
        // The trees rustle as hard as the wind blows, and more in gusts.
        let blowing = self.wind.speed.value.clamp(0.0, 2.0);
        let brushed = s.rustle_bed.max(0.0) * (0.2 + blowing * blowing);
        for (out, leaves) in out.iter_mut().zip(&mut self.bed) {
            *out += leaves.next(brushed, s, f, self.rate, retune) * s.rustle_gain;
        }
        for slot in &mut self.bursts {
            let Some(burst) = slot else { continue };
            let level = burst.envelope.next();
            let x = burst.leaves.next(level, s, f, self.rate, retune);
            let x = x * s.rustle_gain * s.rustle_click.clamp(0.0, 20.0);
            out[0] += x * burst.gain[0];
            out[1] += x * burst.gain[1];
            if burst.envelope.is_done() {
                *slot = None;
            }
        }
        let duck = duck.min(1.0);
        for slot in &mut self.groans {
            let Some(groan) = slot else { continue };
            let [left, right] = groan.next(s, self.rate, retune, duck);
            out[0] += left * s.ice_gain;
            out[1] += right * s.ice_gain;
            if groan.is_done() {
                *slot = None;
            }
        }

        let open = self.open.next(if self.muted { 0.0 } else { 1.0 }, f.mute);
        self.started = (self.started + 1.0 / (s.fade_in.max(0.01) * self.rate)).min(1.0);
        let master = s.master.max(0.0) * open * self.started;
        let mixed = out.map(|x| limit(x * master));
        if mixed.iter().all(|x| x.is_finite()) {
            mixed
        } else {
            // A filter blew up: start the voices again rather than stay broken.
            self.wind = WindVoice::new(self.strikes);
            self.groans = Default::default();
            self.crackles = std::array::from_fn(|i| Crackle::new(self.strikes.wrapping_add(i as u32)));
            self.echo = Echo::new(self.rate);
            self.echo.tune(self.settings.crackle_echo_time, self.rate);
            self.bed = [Leaves::new(self.strikes), Leaves::new(!self.strikes)];
            self.bursts = Default::default();
            [0.0; 2]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Rng;

    const RATE: u32 = 48_000;

    fn render(synth: &mut Synth, seconds: f32) -> Vec<[f32; 2]> {
        (0..(seconds * RATE as f32) as usize).map(|_| synth.next_sample()).collect()
    }

    fn rms(samples: &[[f32; 2]], side: usize) -> f32 {
        (samples.iter().map(|s| s[side] * s[side]).sum::<f32>() / samples.len() as f32).sqrt()
    }

    fn synth(settings: Audio) -> Synth {
        Synth::new(RATE, Audio { fade_in: 0.01, ..settings }, 1)
    }

    #[test]
    fn output_stays_within_bounds_under_random_settings() {
        let mut rng = Rng::new(7);
        let mut synth = synth(Audio::default());
        for _ in 0..300 {
            let mut wild = |hi: f32| rng.range(-0.2 * hi, hi);
            let settings = Audio {
                web_buffer_frames: 2048,
                max_groans: wild(40.0).max(0.0) as u32,
                master: wild(20.0),
                wind_gain: wild(20.0),
                ice_gain: wild(20.0),
                wind_reference: wild(20.0),
                wind_floor: wild(2.0),
                wind_exponent: wild(6.0),
                wind_cutoff: [wild(30_000.0), wild(30_000.0)],
                wind_whistle: wild(10.0),
                wind_smoothing: wild(1.0),
                groan_near: wild(50.0),
                groan_decay: wild(10.0),
                groan_lead: wild(0.05),
                groan_hold: wild(2.0),
                crackle_gain: wild(20.0),
                crackle_band: [wild(30_000.0), wild(30_000.0)],
                crackle_density: [wild(100_000.0), wild(1000.0)],
                crackle_click_time: [wild(0.1), wild(0.1)],
                crackle_q: wild(50.0),
                crackle_body: wild(10.0),
                crackle_body_hz: [wild(30_000.0), wild(30_000.0)],
                crackle_body_time: wild(1.0),
                crackle_echo: wild(10.0),
                crackle_echo_time: wild(10.0),
                crackle_click: wild(10.0),
                crackle_pause: wild(10.0),
                crackle_snap: wild(10.0),
                crackle_snap_time: wild(0.1),
                crackle_min_run: wild(2.0),
                crackle_shower_density: wild(10_000.0),
                crackle_shower_level: wild(10.0),
                groan_pan: wild(3.0),
                boom_hz: wild(1000.0),
                creak_hz: [wild(30_000.0), wild(30_000.0)],
                mute_fade: wild(0.1),
                fade_in: wild(0.1),
                rustle_gain: wild(20.0),
                rustle_click: wild(40.0),
                rustle_bed: wild(10.0),
                rustle_band: [wild(30_000.0), wild(30_000.0)],
                rustle_density: wild(100_000.0),
                rustle_decay: wild(10.0),
                rustle_near: wild(100.0),
                wind_q: wild(40.0),
                wind_whistle_ratio: wild(40.0),
                wind_whistle_q: wild(40.0),
                groan_spread: wild(40.0),
                boom_gain: wild(40.0),
                boom_drop: wild(40.0),
                creak_gain: wild(40.0),
                creak_q: wild(40.0),
                creak_noise: wild(40.0),
                crackle_snap_q: wild(40.0),
                crackle_body_q: wild(40.0),
                crackle_echo_damping: wild(40.0),
                rustle_attack: wild(40.0),
                twig_share: wild(40.0),
                twig_hz: [wild(3000.0), wild(3000.0)],
            };
            synth.set(settings, wild(80.0), wild(1.0) > 0.8);
            synth.tip(
                (wild(12.0).max(0.0)) as usize,
                Tip {
                    id: wild(5.0).max(0.0) as u32,
                    pan: wild(4.0),
                    distance: wild(100.0),
                    speed: wild(40.0),
                    legs: wild(100.0).max(0.0) as u32,
                    spread: wild(5.0),
                    runs: wild(5.0).max(0.0) as u32,
                },
            );
            synth.strike(Strike {
                kind: match wild(4.0) as i32 {
                    0 => StrikeKind::Snap,
                    3 => StrikeKind::Rustle,
                    k => StrikeKind::Groan { breaks: k == 1 },
                },
                pan: wild(4.0),
                distance: wild(100.0),
                strength: wild(10.0),
            });
            for [l, r] in render(&mut synth, 0.02) {
                assert!(l.abs() <= 1.0 && r.abs() <= 1.0, "{l} {r}");
            }
        }
        synth.set(Audio::default(), f32::NAN, false);
        assert!(render(&mut synth, 0.1).iter().flatten().all(|x| x.is_finite()));
    }

    #[test]
    fn the_wind_gets_louder_and_brighter_with_its_speed() {
        let at = |speed| {
            let wind = Audio { rustle_bed: 0.0, ..Audio::default() };
            let mut synth = synth(wind);
            synth.set(wind, speed, false);
            render(&mut synth, 1.0);
            let out = render(&mut synth, 2.0);
            // How much the signal changes sample to sample, against its size.
            let change: Vec<[f32; 2]> = out.windows(2).map(|w| [w[1][0] - w[0][0], 0.0]).collect();
            (rms(&out, 0), rms(&change, 0) / rms(&out, 0))
        };
        let (calm, gust) = (at(4.0), at(12.0));
        assert!(gust.0 > calm.0 * 2.0, "level {calm:?} {gust:?}");
        assert!(gust.1 > calm.1 * 1.3, "brightness {calm:?} {gust:?}");
        let still = at(0.0).0;
        assert!(still > 1e-3 && still < calm.0, "a lull is quiet, not silent: {still}");
    }

    fn groan(breaks: bool, pan: f32, distance: f32) -> Strike {
        Strike { kind: StrikeKind::Groan { breaks }, pan, distance, strength: 1.0 }
    }

    /// Without the wind and its rustling, so only what is struck sounds.
    fn ice() -> Audio {
        Audio { wind_gain: 0.0, rustle_bed: 0.0, ..Audio::default() }
    }

    fn tip(speed: f32, runs: u32) -> Tip {
        Tip { id: 1, pan: 0.0, distance: 5.0, speed, legs: 6, spread: 0.2, runs }
    }

    fn mono(samples: &[[f32; 2]]) -> f32 {
        rms(samples, 0)
    }

    fn peak(samples: &[[f32; 2]]) -> f32 {
        samples.iter().fold(0.0, |m, s| m.max(s[0].abs()))
    }

    /// Zero crossings a second.
    fn pitch(samples: &[[f32; 2]]) -> f32 {
        let crossings = samples.windows(2).filter(|w| w[0][0] * w[1][0] < 0.0).count();
        crossings as f32 * RATE as f32 / samples.len() as f32
    }

    #[test]
    fn a_groan_swells_to_its_peak_at_the_break_then_dies_and_pans() {
        let mut synth = synth(ice());
        synth.strike(groan(true, -1.0, 5.0));
        let start = render(&mut synth, 0.3);
        render(&mut synth, 1.6);
        let before = render(&mut synth, 0.1);
        let after = render(&mut synth, 0.1);
        render(&mut synth, 0.6);
        let late = render(&mut synth, 0.3);
        assert!(mono(&before) > mono(&start) * 5.0, "{} {}", mono(&start), mono(&before));
        assert!(mono(&after) > mono(&before), "no boom at the break");
        assert!(mono(&late) < mono(&after) * 0.1);
        assert!(mono(&before) > rms(&before, 1) * 2.0, "panned left");
        render(&mut synth, 3.0);
        assert!(synth.groans.iter().all(Option::is_none));
    }

    #[test]
    fn a_false_alarm_has_no_thump() {
        let after = |breaks| {
            let mut synth = synth(ice());
            synth.strike(groan(breaks, 0.0, 5.0));
            let lead = render(&mut synth, 2.0);
            (lead, render(&mut synth, 0.1))
        };
        let (broke, held) = (after(true), after(false));
        assert_eq!(broke.0, held.0, "they swell alike");
        assert!(mono(&broke.1) > mono(&held.1) * 1.3, "{} {}", mono(&broke.1), mono(&held.1));
        assert!(mono(&held.1) < mono(&held.0[held.0.len() - 4_800..]), "it didn't fade");
    }

    #[test]
    fn far_cracks_are_quieter_and_only_so_many_play() {
        let level = |distance| {
            let mut synth = synth(ice());
            synth.strike(groan(true, 0.0, distance));
            mono(&render(&mut synth, 2.5))
        };
        assert!(level(5.0) > level(50.0) * 1.5);
        let mut synth = synth(Audio { max_groans: 2, ..Audio::default() });
        for _ in 0..5 {
            synth.strike(groan(true, 0.0, 5.0));
        }
        assert_eq!(synth.groans.iter().flatten().count(), 2);
    }

    #[test]
    fn a_new_arm_showers_while_its_burst_spreads() {
        let level = |legs| {
            let mut synth = synth(ice());
            render(&mut synth, 0.1);
            synth.tip(0, Tip { legs, ..tip(20.0, 1) });
            render(&mut synth, 0.05);
            let shower = mono(&render(&mut synth, 0.15));
            render(&mut synth, 0.05);
            (shower, mono(&render(&mut synth, 1.0)))
        };
        let (shower, stream) = level(6);
        assert!(shower > stream * 1.3, "{shower} {stream}");
        assert!(shower > level(2).0 * 1.1, "not denser with more legs");
    }

    #[test]
    fn the_crackle_snaps_ticks_and_stops() {
        let mut synth = synth(ice());
        render(&mut synth, 0.1);
        synth.tip(0, tip(20.0, 1));
        render(&mut synth, 0.5);
        synth.tip(0, tip(0.0, 1));
        render(&mut synth, 0.1);
        let paused = render(&mut synth, 2.0);
        assert!(mono(&paused) > 1e-4, "silent in a pause");
        synth.tip(0, tip(20.0, 2));
        let snap = render(&mut synth, 0.01);
        assert!(peak(&snap) > peak(&paused) * 2.0, "{} {}", peak(&snap), peak(&paused));
        let running = render(&mut synth, 1.0);
        assert!(mono(&running) > mono(&paused) * 2.0);
        assert!(peak(&snap) > peak(&running[4800..]), "the snap is the loudest");
        // A run that began and ended between two buffers still snaps.
        synth.tip(0, tip(0.0, 2));
        render(&mut synth, 0.5);
        synth.tip(0, tip(0.0, 3));
        assert!(peak(&render(&mut synth, 0.01)) > peak(&paused) * 2.0);
        synth.tip(0, Tip::default());
        // Past the echo.
        render(&mut synth, 2.0);
        assert!(peak(&render(&mut synth, 1.0)) < 1e-4);
    }

    #[test]
    fn the_crackle_sits_above_the_groan() {
        let mut crackle = synth(ice());
        crackle.tip(0, tip(20.0, 1));
        let mut groaning = synth(ice());
        groaning.strike(groan(true, 0.0, 5.0));
        let (high, low) = (pitch(&render(&mut crackle, 1.0)), pitch(&render(&mut groaning, 2.0)));
        assert!(high > low * 2.0, "{high} {low}");
    }

    #[test]
    fn a_lone_snap_plays_once() {
        let mut synth = synth(ice());
        render(&mut synth, 0.1);
        synth.strike(Strike { kind: StrikeKind::Snap, pan: 0.0, distance: 5.0, strength: 1.0 });
        assert!(peak(&render(&mut synth, 0.02)) > 0.02);
        render(&mut synth, 2.0);
        assert!(peak(&render(&mut synth, 1.0)) < 1e-4);
        assert!(synth.groans.iter().all(Option::is_none));
    }

    #[test]
    fn a_rustle_dies_away_and_ends_on_its_side() {
        let mut synth = synth(ice());
        render(&mut synth, 0.1);
        let rustle = Strike { kind: StrikeKind::Rustle, pan: -1.0, distance: 30.0, strength: 1.0 };
        synth.strike(rustle);
        let early = render(&mut synth, 0.3);
        assert!(early.iter().flatten().all(|x| x.abs() <= 1.0));
        assert!(mono(&early) > 1e-3, "{}", mono(&early));
        assert!(mono(&early) > rms(&early, 1) * 2.0, "panned left");
        render(&mut synth, 0.7);
        assert!(mono(&render(&mut synth, 0.3)) < mono(&early) * 0.3);
        render(&mut synth, 1.0);
        assert!(synth.bursts.iter().all(Option::is_none));
        assert!(peak(&render(&mut synth, 0.5)) < 1e-4);
        for _ in 0..10 {
            synth.strike(rustle);
        }
        assert_eq!(synth.bursts.iter().flatten().count(), RUSTLE_VOICES);
    }

    #[test]
    fn the_trees_rustle_harder_in_a_stronger_wind() {
        let at = |speed| {
            let trees = Audio { wind_gain: 0.0, ..Audio::default() };
            let mut synth = synth(trees);
            synth.set(trees, speed, false);
            render(&mut synth, 2.0);
            mono(&render(&mut synth, 2.0))
        };
        let (lull, gust) = (at(2.0), at(12.0));
        assert!(lull > 1e-4 && gust > lull * 3.0, "{lull} {gust}");
    }

    #[test]
    fn the_thump_ducks_under_a_snap() {
        let s = ice();
        let mut groan = Groan::new(true, groan(true, 0.0, 5.0), &Audio { groan_lead: 0.0, ..s }, RATE as f32, 1);
        let mut same = Groan::new(true, self::groan(true, 0.0, 5.0), &Audio { groan_lead: 0.0, ..s }, RATE as f32, 1);
        let (mut open, mut ducked) = (0.0, 0.0);
        for i in 0..2400 {
            let retune = i % 16 == 0;
            open += groan.next(&s, RATE as f32, retune, 0.0)[0].powi(2);
            ducked += same.next(&s, RATE as f32, retune, 1.0)[0].powi(2);
        }
        assert!(ducked < open * 0.8, "{ducked} {open}");
    }

    #[test]
    fn what_has_died_away_is_zero_not_denormal() {
        let mut synth = synth(ice());
        synth.tip(0, tip(20.0, 1));
        synth.strike(Strike { kind: StrikeKind::Snap, pan: 0.0, distance: 5.0, strength: 1.0 });
        render(&mut synth, 0.5);
        synth.tip(0, Tip::default());
        synth.set(ice(), 0.0, true);
        render(&mut synth, 30.0);
        for voice in &synth.crackles {
            assert_eq!(voice.snap, 0.0);
            for grain in voice.grains.iter().chain([&voice.crack, &voice.body]) {
                assert_eq!((grain.level, grain.filter.z), (0.0, [0.0; 2]));
            }
        }
        assert!(synth.echo.lines.iter().flatten().flatten().all(|&x| x == 0.0));
        assert_eq!(synth.echo.damped, [[0.0; 4]; 2]);
        assert_eq!(synth.open.value, 0.0);
    }

    #[test]
    fn mute_fades_without_a_step_and_comes_back() {
        let mut synth = synth(Audio::default());
        synth.set(Audio::default(), 9.0, false);
        let before = render(&mut synth, 1.0);
        synth.set(Audio::default(), 9.0, true);
        let fading = render(&mut synth, 0.005);
        assert!(rms(&fading, 0) > rms(&before, 0) * 0.3, "cut, not faded");
        render(&mut synth, 0.5);
        assert!(rms(&render(&mut synth, 0.2), 0) < 1e-4);
        synth.set(Audio::default(), 9.0, false);
        render(&mut synth, 0.5);
        assert!(rms(&render(&mut synth, 0.5), 0) > rms(&before, 0) * 0.5);
    }
}

//! The cracks in the ice ([ice](../../docs/features/ice.md#cracks)): clicked or
//! natural, growing, chaining, running in stutters and refreezing. They push the
//! heightfield in `ice.rs` with `Kick`s.

use std::collections::VecDeque;
use std::f32::consts::TAU;

use glam::{Vec2, Vec3};

use super::ice::{DRAW_STEP, Kick, SHORE_CLEARANCE, clear};
use crate::gpu::lines::{self, Material, Segment};
use crate::params;
use crate::scene::Rng;
use crate::scene::lake::Sdf;

// Sizes and speeds set by eye are in `params::Ice` and `Palette`. The other
// numbers here shape the random paths: how much they wander, fork and thin.

/// Headings a crack tries; it keeps the one that runs furthest.
const HEADING_TRIES: usize = 4;

/// What a crack sounds like beyond its running tip ([audio](../../docs/features/audio.md)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sound {
    /// The ice groaning at `at` (world X, Z), `audio.groan_lead` before it
    /// breaks there, or before it holds.
    Groan { at: Vec2, breaks: bool },
    /// A click that grew no arm.
    Snap { at: Vec2 },
}

/// An arm still growing, as the ear follows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Running {
    /// The arm's own, never 0.
    pub id: u32,
    /// Where its tip is, as world (X, Z).
    pub at: Vec2,
    /// The tip's speed, m/s; 0 while it pauses.
    pub speed: f32,
    /// Legs of its burst.
    pub legs: u32,
    /// How long its burst takes to spread, s.
    pub spread: f32,
    /// Runs its tip has set off on, from 1.
    pub runs: u32,
}

/// A crack decided but not yet shown: its arm, if one can grow.
struct Plan {
    from: Vec2,
    /// The chain it branches from.
    chain: Option<u64>,
    arm: Option<Arm>,
    /// Whether no arm grows because its chain is full.
    full: bool,
}

/// One straight piece of the burst around a crack's start.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shard {
    a: Vec2,
    b: Vec2,
    /// How far the burst has to have spread to reach each end, in metres.
    reach: [f32; 2],
    /// Width, as a share of the crack's: legs thin toward their ends.
    width: f32,
}

impl Shard {
    /// The end of the part that shows once the burst has spread to `front`.
    fn end(&self, front: f32) -> Option<Vec2> {
        let [from, to] = self.reach;
        (from < front).then(|| self.a.lerp(self.b, ((front - from) / (to - from).max(1e-6)).min(1.0)))
    }
}

/// The burst around `from`: uneven jagged legs all round, some forked, with
/// broken arcs between neighbours. `taken` is the heading of the arm itself,
/// which the legs keep off.
fn burst(rng: &mut Rng, from: Vec2, taken: f32, params: &params::Ice, allowed: impl Fn(Vec2) -> bool) -> Vec<Shard> {
    let [lo, hi] = params.star_legs;
    let (lo, hi) = (lo.min(hi).min(16), lo.max(hi).min(16));
    let count = lo + (rng.next_u64() % u64::from(hi - lo + 1)) as u32;
    let [short, long] = params.star_length;
    let (short, long) = (short.min(long).max(0.0), short.max(long).clamp(0.0, 20.0));
    let mut shards = Vec::new();
    // A jagged leg that starts `reach` from the centre; returns its points.
    let leg = |rng: &mut Rng, shards: &mut Vec<Shard>, start: Vec2, heading: f32, length: f32, reach: f32, width: f32| {
        let mut points = vec![(start, reach)];
        let (mut p, mut l) = (start, 0.0);
        while l < length - 1e-3 {
            let step = (params.star_step.max(0.1) * rng.range(0.6, 1.4)).min(length - l);
            let next = p + Vec2::from_angle(heading + rng.range(-0.55, 0.55)) * step;
            if !allowed(next) {
                break;
            }
            shards.push(Shard {
                a: p,
                b: next,
                reach: [reach + l, reach + l + step],
                width: width * (1.0 - 0.55 * l / length),
            });
            l += step;
            p = next;
            points.push((p, reach + l));
        }
        points
    };

    let mut legs = Vec::new();
    for k in 0..count {
        // Spaced round the circle with the arm as one more of them.
        let heading = taken + TAU * (k as f32 + 1.0 + rng.range(-0.3, 0.3)) / (count + 1) as f32;
        let length = rng.range(short, long);
        let points = leg(rng, &mut shards, from, heading, length, 0.0, 0.9);
        if points.len() > 2 && rng.unit() < params.star_fork {
            let (at, reach) = points[1 + (rng.next_u64() % (points.len() - 2) as u64) as usize];
            let side = if rng.unit() < 0.5 { 1.0 } else { -1.0 };
            let turn = heading + side * rng.range(0.5, 1.1);
            let branch = length * rng.range(0.25, 0.5);
            leg(rng, &mut shards, at, turn, branch, reach, 0.6);
        }
        legs.push((heading, points));
    }

    // Arcs: a bent chord from one leg to the next, about as far out on both.
    for i in 0..legs.len() {
        let ((h0, a), (h1, b)) = (&legs[i], &legs[(i + 1) % legs.len()]);
        if legs.len() < 2 || (h1 - h0).rem_euclid(TAU) > 2.0 || rng.unit() >= params.star_ring {
            continue;
        }
        let reach = a[a.len() - 1].1.min(b[b.len() - 1].1) * rng.range(0.35, 0.8);
        let at = |points: &[(Vec2, f32)]| points.iter().find(|p| p.1 >= reach).map(|p| p.0);
        let (Some(p), Some(q)) = (at(a), at(b)) else { continue };
        let middle = from + ((p + q) * 0.5 - from) * rng.range(0.9, 1.3);
        if reach > 0.0 && allowed(middle) {
            for (k, (a, b)) in [(p, middle), (middle, q)].into_iter().enumerate() {
                let reach = [reach + 0.2 * k as f32, reach + 0.2 * (k + 1) as f32];
                shards.push(Shard { a, b, reach, width: 0.5 });
            }
        }
    }
    shards
}

/// One arm of a crack: a wandering line whose tip runs out from its first
/// point in bursts.
#[derive(Debug)]
struct Arm {
    /// Set when it is shown; never 0 from then on.
    id: u32,
    chain: u64,
    /// World (X, Z); the first point is where it starts.
    path: Vec<Vec2>,
    /// Length along the path at each point.
    along: Vec<f32>,
    born: f32,
    /// The tip's run as (seconds after `born`, length reached), from (0, 0),
    /// at each change between running and pausing.
    run: Vec<(f32, f32)>,
    /// Seconds after `born` at which the tip sets off after a pause.
    restarts: Vec<f32>,
    /// Restarts whose kicks have fired.
    fired: usize,
    /// When it last kicked: its start or a restart. It flashes from then.
    lit: f32,
    /// The burst around its first point.
    star: Vec<Shard>,
}

impl Arm {
    fn new(chain: u64, path: Vec<Vec2>, born: f32, rng: &mut Rng, params: &params::Ice) -> Self {
        let along: Vec<f32> = std::iter::once(0.0)
            .chain(path.windows(2).scan(0.0, |l, w| {
                *l += w[0].distance(w[1]);
                Some(*l)
            }))
            .collect();
        let (run, restarts) = plan_run(*along.last().unwrap_or(&0.0), rng, params);
        Self {
            id: 0,
            chain,
            path,
            along,
            born,
            run,
            restarts,
            fired: 0,
            lit: born,
            star: Vec::new(),
        }
    }

    fn length(&self) -> f32 {
        *self.along.last().unwrap_or(&0.0)
    }

    /// How far the tip has run `age` seconds after the arm was born.
    fn tip(&self, age: f32) -> f32 {
        let i = self.run.partition_point(|&(t, _)| t <= age);
        match (self.run.get(i.wrapping_sub(1)), self.run.get(i)) {
            (Some(&(t0, l0)), Some(&(t1, l1))) => l0 + (l1 - l0) * ((age - t0) / (t1 - t0).max(1e-6)),
            (_, None) => self.length(),
            (None, Some(_)) => 0.0,
        }
    }

    /// The tip's speed `age` seconds after the arm was born: 0 while it pauses.
    fn speed(&self, age: f32) -> f32 {
        let i = self.run.partition_point(|&(t, _)| t <= age);
        match (self.run.get(i.wrapping_sub(1)), self.run.get(i)) {
            (Some(&(t0, l0)), Some(&(t1, l1))) => (l1 - l0) / (t1 - t0).max(1e-6),
            _ => 0.0,
        }
    }

    /// The point `length` along the path, and the direction there.
    fn point(&self, length: f32) -> (Vec2, Vec2) {
        let i = self.along.partition_point(|&l| l < length).clamp(1, self.path.len().max(2) - 1);
        let (a, b) = (self.path[i - 1], self.path[i]);
        let f = (length - self.along[i - 1]) / (self.along[i] - self.along[i - 1]).max(1e-6);
        (a.lerp(b, f.clamp(0.0, 1.0)), (b - a).normalize_or_zero())
    }

    /// The nearest point to `p` on the part drawn by `age`, the arm or its
    /// burst: its distance, the point and the direction there.
    fn nearest(&self, p: Vec2, age: f32, params: &params::Ice) -> Option<(f32, Vec2, Vec2)> {
        let shown = self.tip(age);
        let arm = self.path.windows(2).zip(&self.along).take_while(|(_, l)| **l < shown).map(|(w, &l)| {
            let (a, b) = (w[0], w[1]);
            (a, a + (b - a) * ((shown - l) / a.distance(b).max(1e-6)).min(1.0))
        });
        let front = age.max(0.0) * params.star_speed.max(0.0);
        let star = self.star.iter().filter_map(|s| Some((s.a, s.end(front)?)));
        arm.chain(star)
            .map(|(a, b)| {
                let d = b - a;
                let q = a + d * ((p - a).dot(d) / d.length_squared().max(1e-9)).clamp(0.0, 1.0);
                (p.distance(q), q, d.normalize_or_zero())
            })
            .min_by(|x, y| x.0.total_cmp(&y.0))
    }
}

/// A stuttering run over `length` metres: bursts at `crack_speed` with
/// pauses between. Returns the run's key points and the restarts.
fn plan_run(length: f32, rng: &mut Rng, params: &params::Ice) -> (Vec<(f32, f32)>, Vec<f32>) {
    let speed = params.crack_speed.max(0.5);
    let sorted = |[a, b]: [f32; 2], min: f32| (a.min(b).max(min), a.max(b).max(min));
    let (burst_lo, burst_hi) = sorted(params.crack_burst, 0.1);
    let (pause_lo, pause_hi) = sorted(params.crack_pause, 0.0);
    let (mut t, mut l) = (0.0, 0.0);
    let (mut run, mut restarts) = (vec![(0.0, 0.0)], Vec::new());
    while l < length - 1e-3 {
        let burst = rng.range(burst_lo, burst_hi).min(length - l);
        l += burst;
        t += burst / speed;
        run.push((t, l));
        if l < length - 1e-3 {
            t += rng.range(pause_lo, pause_hi);
            run.push((t, l));
            restarts.push(t);
        }
    }
    (run, restarts)
}

/// A crack's arms that refreeze together: an arm and every arm branched from it.
#[derive(Debug)]
struct Chain {
    id: u64,
    /// When an arm was last added.
    touched: f32,
    /// Set when the arm cap made it refreeze early.
    forced: Option<f32>,
}

impl Chain {
    /// How much of it is left: 1 until it starts to refreeze, then down to 0.
    fn left(&self, time: f32, params: &params::Ice) -> f32 {
        let from = self.forced.unwrap_or(self.touched + params.heal_time.max(0.0));
        (1.0 - (time - from).max(0.0) / params.refreeze_fade.max(1e-3)).clamp(0.0, 1.0)
    }

    /// Whether it has started to refreeze, or been made to.
    fn refreezing(&self, time: f32, params: &params::Ice) -> bool {
        self.forced.is_some() || time > self.touched + params.heal_time.max(0.0)
    }
}

/// A wandering path from `from` along `heading`, up to `length`, while
/// `allowed`.
fn walk(rng: &mut Rng, from: Vec2, heading: f32, length: f32, step: f32, allowed: impl Fn(Vec2) -> bool) -> Vec<Vec2> {
    let (mut path, mut p, mut heading, mut l) = (vec![from], from, heading, 0.0);
    while l < length - 1e-3 {
        heading += rng.range(-0.3, 0.3);
        let step = (step.max(0.1) * rng.range(0.6, 1.3)).min(length - l);
        let next = p + Vec2::from_angle(heading + rng.range(-0.25, 0.25)) * step;
        if !allowed(next) {
            break;
        }
        path.push(next);
        p = next;
        l += step;
    }
    path
}

/// The cracks in the ice: none at first, then those clicked and the rare
/// natural ones, from the run's seed. A crack started near another branches
/// from it; a chain refreezes once it is left alone.
pub struct Cracks {
    sdf: Sdf,
    tripod: Vec2,
    rng: Rng,
    /// When the next natural crack breaks.
    next: Option<f32>,
    /// When the next groan that holds starts.
    next_hold: Option<f32>,
    /// Natural cracks that have groaned, and when each breaks.
    pending: VecDeque<(f32, Plan)>,
    next_arm: u32,
    /// Sounds not yet given to the audio.
    sounds: Vec<Sound>,
    chains: Vec<Chain>,
    arms: Vec<Arm>,
    next_chain: u64,
    /// Kicks not yet given to the ice, oldest first.
    kicks: VecDeque<Kick>,
}

impl Cracks {
    /// `sdf` is the lake's, `tripod` where the tripod stands (world X, Z).
    pub fn new(sdf: Sdf, tripod: Vec2, seed: u32) -> Self {
        Self {
            sdf,
            tripod,
            rng: Self::rng(seed),
            next: None,
            next_hold: None,
            pending: VecDeque::new(),
            next_arm: 0,
            sounds: Vec::new(),
            chains: Vec::new(),
            arms: Vec::new(),
            next_chain: 0,
            kicks: VecDeque::new(),
        }
    }

    fn rng(seed: u32) -> Rng {
        Rng::new(u64::from(seed) ^ 0xc4ac_0000_0000)
    }

    /// Carry on with another seed, keeping the cracks there are.
    pub fn reseed(&mut self, seed: u32) {
        self.rng = Self::rng(seed);
        self.next = None;
        self.next_hold = None;
    }

    /// Crack the ice at `at` (world X, Z), if it is on the ice. Returns
    /// whether it was, so a click off the ice is left for others.
    pub fn click(&mut self, at: Vec2, time: f32, params: &params::Ice) -> bool {
        let Some(plan) = self.decide(at, time, params, false) else {
            return false;
        };
        if plan.arm.is_none() {
            self.sounds.push(Sound::Snap { at: plan.from });
        }
        self.show(plan, time, params);
        true
    }

    /// Natural cracks that groan or break by `time`, groans that hold, the
    /// kicks of tips setting off again, and refreezing.
    pub fn update(&mut self, time: f32, params: &params::Ice, audio: &params::Audio) {
        let sorted = |[a, b]: [f32; 2]| (a.min(b).max(0.5), a.max(b).max(0.5));
        let (lo, hi) = sorted(params.crack_interval);
        let lead = audio.groan_lead.clamp(0.0, 30.0);

        // Groan `lead` ahead, the crack decided there and then.
        let next = *self.next.get_or_insert_with(|| time + self.rng.range(lo, hi));
        if time >= next - lead {
            let breaks_at = time + lead;
            self.next = Some(breaks_at + self.rng.range(lo, hi));
            if let Some(at) = self.clear_spot() {
                let plan = self.decide(at, time, params, true).filter(|p| p.arm.is_some());
                let at = plan.as_ref().map_or(at, |p| p.from);
                self.sounds.push(Sound::Groan { at, breaks: plan.is_some() });
                self.pending.extend(plan.map(|p| (breaks_at, p)));
            }
        }
        while self.pending.front().is_some_and(|p| p.0 <= time) {
            if let Some((_, plan)) = self.pending.pop_front() {
                self.show(plan, time, params);
            }
        }

        // Groans that hold come on their own schedule, often enough to be
        // `groan_hold` of all groans.
        let hold = audio.groan_hold.clamp(0.0, 0.9);
        if hold > 0.0 {
            let apart = (1.0 - hold) / hold;
            let next = *self
                .next_hold
                .get_or_insert_with(|| time + (self.rng.range(lo, hi) * apart).max(lo));
            if time >= next {
                self.next_hold = Some(time + self.rng.range(lo, hi) * apart);
                if let Some(at) = self.clear_spot() {
                    self.sounds.push(Sound::Groan { at, breaks: false });
                }
            }
        } else {
            self.next_hold = None;
        }

        for arm in &mut self.arms {
            while let Some(&restart) = arm.restarts.get(arm.fired)
                && arm.born + restart <= time
            {
                arm.fired += 1;
                arm.lit = arm.born + restart;
                let length = arm.run.iter().find(|&&(t, _)| t >= restart).map_or(0.0, |r| r.1);
                self.kicks.push_back(Kick {
                    at: arm.point(length).0,
                    share: params.tip_kick.max(0.0),
                    ring: params.tip_ring.max(0.0),
                });
            }
        }

        let gone: Vec<u64> = self
            .chains
            .iter()
            .filter(|c| c.left(time, params) <= 0.0)
            .map(|c| c.id)
            .collect();
        self.remove(&gone);
    }

    /// Up to `n` kicks for the ice, oldest first.
    pub fn take_kicks(&mut self, n: usize) -> Vec<Kick> {
        let n = n.min(self.kicks.len());
        self.kicks.drain(..n).collect()
    }

    /// The sounds since the last call.
    pub fn take_sounds(&mut self) -> Vec<Sound> {
        std::mem::take(&mut self.sounds)
    }

    /// The arms still growing at `time`, oldest first.
    pub fn running<'a>(&'a self, time: f32, params: &'a params::Ice) -> impl Iterator<Item = Running> + 'a {
        self.arms.iter().filter_map(move |arm| {
            let age = time - arm.born;
            let shown = arm.tip(age);
            let reach = arm.star.iter().map(|s| s.reach[1]).fold(0.0, f32::max);
            (shown < arm.length()).then(|| Running {
                id: arm.id,
                at: arm.point(shown).0,
                speed: arm.speed(age),
                legs: arm.star.iter().filter(|s| s.a == arm.path[0]).count() as u32,
                spread: reach / params.star_speed.max(0.1),
                runs: arm.fired as u32 + 1,
            })
        })
    }

    /// Every arm, as far as its tip has run, with the running tips and fresh
    /// kicks brighter and refreezing chains fading.
    pub fn draw(&self, time: f32, palette: &params::Palette, params: &params::Ice, out: &mut Vec<Segment>) {
        let flash = palette.crack_flash.max(1.0) - 1.0;
        for arm in &self.arms {
            let Some(chain) = self.chains.iter().find(|c| c.id == arm.chain) else { continue };
            let age = time - arm.born;
            let shown = arm.tip(age);
            let lit = (-(time - arm.lit).max(0.0) / params.flash_time.max(1e-3)).exp();
            let intensity = chain.left(time, params) * (1.0 + flash * lit);
            let tip = if shown < arm.length() { palette.crack_tip.max(0.0) } else { 1.0 };
            for (w, &l) in arm.path.windows(2).zip(&arm.along) {
                if l >= shown {
                    break;
                }
                let (a, b) = (w[0], w[1]);
                let piece = a.distance(b);
                let end = (shown - l).min(piece);
                let n = (end / DRAW_STEP).ceil().max(1.0) as u32;
                for k in 0..n {
                    let at = |k: u32| a.lerp(b, end / piece.max(1e-6) * k as f32 / n as f32);
                    let (p, q) = (at(k), at(k + 1));
                    let mut segment =
                        Segment::new(Vec3::new(p.x, 0.0, p.y), Vec3::new(q.x, 0.0, q.y), Material::Crack)
                            .with_flags(lines::JOINT);
                    let near_tip = l + end * (k + 1) as f32 / n as f32 > shown - palette.crack_tip_length;
                    segment.intensity = intensity * if near_tip { tip } else { 1.0 };
                    out.push(segment);
                }
            }
            let front = age.max(0.0) * params.star_speed.max(0.0);
            for shard in &arm.star {
                let Some(q) = shard.end(front) else { continue };
                let p = shard.a;
                let mut segment = Segment::new(Vec3::new(p.x, 0.0, p.y), Vec3::new(q.x, 0.0, q.y), Material::Crack)
                    .with_flags(lines::JOINT);
                segment.intensity = intensity * palette.crack_star.max(0.0);
                segment.width = shard.width;
                out.push(segment);
            }
        }
    }

    /// A random spot where a natural crack may start.
    fn clear_spot(&mut self) -> Option<Vec2> {
        let (origin, size) = (self.sdf.origin, self.sdf.size);
        (0..100)
            .map(|_| origin + size * Vec2::new(self.rng.unit(), self.rng.unit()))
            .find(|&p| clear(&self.sdf, self.tripod, p))
    }

    fn arms_of(&self, chain: u64) -> usize {
        self.arms.iter().filter(|a| a.chain == chain).count()
    }

    /// Work out a crack at `at`: a branch from the nearest crack within
    /// `chain_radius`, or else a new chain. Natural cracks keep clear of the
    /// beam, the tripod and the shore. `None` off the ice.
    fn decide(&mut self, at: Vec2, time: f32, params: &params::Ice, natural: bool) -> Option<Plan> {
        let depth = -self.sdf.sample(at);
        if depth <= 0.0 {
            return None;
        }
        let near = self
            .arms
            .iter()
            .filter(|arm| {
                self.chains
                    .iter()
                    .any(|c| c.id == arm.chain && !c.refreezing(time, params))
            })
            .filter_map(|arm| arm.nearest(at, time - arm.born, params).map(|n| (arm.chain, n)))
            .filter(|(_, (d, _, _))| *d <= params.chain_radius.max(0.0))
            .min_by(|x, y| x.1.0.total_cmp(&y.1.0));
        let (sdf, tripod, rng) = (&self.sdf, self.tripod, &mut self.rng);
        let (chain, from, headings): (Option<u64>, Vec2, Vec<f32>) = match near {
            // Away from the crack, on the side of the click.
            Some((chain, (_, from, along))) => {
                let off = at - from;
                let side = if off.length() > 0.05 {
                    along.perp_dot(off).signum()
                } else if rng.unit() < 0.5 {
                    1.0
                } else {
                    -1.0
                };
                let base = along.to_angle();
                let headings = (0..HEADING_TRIES).map(|_| base + side * rng.range(0.6, 1.3)).collect();
                (Some(chain), from, headings)
            }
            None => (None, at, (0..HEADING_TRIES).map(|_| rng.range(0.0, TAU)).collect()),
        };
        // A click by the shore still cracks, inward.
        let margin = SHORE_CLEARANCE.min(0.8 * -sdf.sample(from));
        let allowed = |p: Vec2| {
            if natural {
                clear(sdf, tripod, p)
            } else {
                sdf.sample(p) < -margin
            }
        };
        let (lo, hi) = (params.arm_length[0].max(0.0), params.arm_length[1].max(params.arm_length[0]).max(0.0));
        let length = rng.range(lo, hi);
        let path = headings
            .into_iter()
            .map(|h| walk(rng, from, h, length, params.arm_step, allowed))
            .max_by_key(|p| p.len())
            .unwrap_or_default();

        // A full chain still kicks and stays, but grows no more.
        let full = chain.is_some_and(|id| self.arms_of(id) >= params.max_arms.max(1) as usize);
        let arm = (path.len() >= 2 && !full).then(|| {
            let taken = (path[1] - path[0]).to_angle();
            let star = burst(&mut self.rng, from, taken, params, allowed);
            let mut arm = Arm::new(0, path, time, &mut self.rng, params);
            arm.star = star;
            arm
        });
        Some(Plan { from, chain, arm, full })
    }

    /// Kick the ice for a crack and let its arm start growing.
    fn show(&mut self, plan: Plan, time: f32, params: &params::Ice) {
        let Plan { from, mut chain, arm, full } = plan;
        self.kicks.push_back(Kick { at: from, share: 1.0, ring: 1.0 });
        // A crack decided a while ago may find its chain filled or refreezing
        // by now: it still grows, as a chain of its own.
        if arm.is_some() {
            chain = chain.filter(|&id| {
                self.chains.iter().any(|c| c.id == id && !c.refreezing(time, params))
                    && self.arms_of(id) < params.max_arms.max(1) as usize
            });
        }
        if arm.is_none() && chain.is_none() && !full {
            return;
        }
        let id = chain.unwrap_or_else(|| {
            self.next_chain += 1;
            self.next_chain
        });
        match self.chains.iter_mut().find(|c| c.id == id) {
            Some(c) => c.touched = time,
            None => self.chains.push(Chain { id, touched: time, forced: None }),
        }
        if let Some(mut arm) = arm {
            self.next_arm = self.next_arm.wrapping_add(1).max(1);
            (arm.id, arm.chain, arm.born, arm.lit) = (self.next_arm, id, time, time);
            self.arms.push(arm);
        }
        self.cap(time, params, id);
    }

    /// Past `max_arms`, the oldest chains other than `keep` refreeze early;
    /// past twice that, they go at once. A chain never holds more than
    /// `max_arms` itself (see `start`).
    fn cap(&mut self, time: f32, params: &params::Ice, keep: u64) {
        let max = params.max_arms.max(1) as usize;
        let arms_of = |arms: &[Arm], id: u64| arms.iter().filter(|a| a.chain == id).count();
        loop {
            let live: usize = self
                .chains
                .iter()
                .filter(|c| !c.refreezing(time, params))
                .map(|c| arms_of(&self.arms, c.id))
                .sum();
            let oldest = self
                .chains
                .iter_mut()
                .filter(|c| c.id != keep && !c.refreezing(time, params))
                .min_by(|a, b| a.touched.total_cmp(&b.touched));
            match oldest {
                Some(chain) if live > max => chain.forced = Some(time),
                _ => break,
            }
        }
        while self.arms.len() > 2 * max {
            let Some(oldest) = self
                .chains
                .iter()
                .filter(|c| c.id != keep)
                .min_by(|a, b| a.touched.total_cmp(&b.touched))
                .map(|c| c.id)
            else {
                break;
            };
            self.remove(&[oldest]);
        }
    }

    fn remove(&mut self, chains: &[u64]) {
        if chains.is_empty() {
            return;
        }
        self.chains.retain(|c| !chains.contains(&c.id));
        self.arms.retain(|a| !chains.contains(&a.chain));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::Layout;
    use crate::scene::lake::Lake;
    use crate::sim::ice::MAX_KICKS;

    /// The default lake, no cracks yet, and where the tripod stands.
    fn lake(seed: u32) -> (Cracks, Vec2) {
        let layout = Layout::default();
        let lake = Lake::new(&layout);
        let tripod = Vec2::new(0.0, lake.near_shore_z - layout.tripod_inset);
        (Cracks::new(lake.sdf, tripod, seed), tripod)
    }

    /// Clear of the beam and the tripod, well out on the ice.
    const OUT: Vec2 = Vec2::new(-12.0, -20.0);

    /// Step the cracks at 60 fps from `from` to `to` seconds, gathering kicks.
    fn run(cracks: &mut Cracks, params: &params::Ice, from: f32, to: f32) -> Vec<(f32, Kick)> {
        let mut kicks = Vec::new();
        let mut frame = (from * 60.0).round() as u32;
        while frame as f32 / 60.0 <= to {
            let time = frame as f32 / 60.0;
            cracks.update(time, params, &params::Audio::default());
            kicks.extend(cracks.take_kicks(MAX_KICKS).into_iter().map(|k| (time, k)));
            frame += 1;
        }
        kicks
    }

    /// What was heard, and what broke, each with when it came.
    type Heard = (Vec<(f32, Sound)>, Vec<(f32, Vec2)>);

    /// Step the cracks at 60 fps up to `to` seconds.
    fn listen(cracks: &mut Cracks, params: &params::Ice, audio: &params::Audio, to: f32) -> Heard {
        let (mut sounds, mut starts) = (Vec::new(), Vec::new());
        for frame in 0..(to * 60.0) as u32 {
            let time = frame as f32 / 60.0;
            cracks.update(time, params, audio);
            sounds.extend(cracks.take_sounds().into_iter().map(|s| (time, s)));
            let kicks = cracks.take_kicks(MAX_KICKS).into_iter();
            starts.extend(kicks.filter(|k| k.share == 1.0).map(|k| (time, k.at)));
        }
        (sounds, starts)
    }

    #[test]
    fn a_natural_crack_groans_first_and_breaks_as_decided() {
        let params = params::Ice { crack_interval: [20.0, 20.0], ..Default::default() };
        let audio = params::Audio { groan_hold: 0.0, ..Default::default() };
        let (mut cracks, _) = lake(3);
        let (sounds, starts) = listen(&mut cracks, &params, &audio, 21.0);
        assert_eq!((sounds.len(), starts.len()), (1, 1));
        let Sound::Groan { at, breaks: true } = sounds[0].1 else { panic!("{:?}", sounds[0]) };
        assert!((starts[0].0 - sounds[0].0 - audio.groan_lead).abs() < 0.03, "{sounds:?} {starts:?}");
        assert_eq!(starts[0].1, at);
        assert_eq!(cracks.arms[0].path[0], at);

        // Nothing shows during the lead.
        let (mut cracks, _) = lake(3);
        listen(&mut cracks, &params, &audio, sounds[0].0 + 1.0);
        assert!(cracks.arms.is_empty() && cracks.pending.len() == 1);
        let decided = cracks.pending[0].1.arm.as_ref().unwrap().path.clone();
        listen_from(&mut cracks, &params, &audio, sounds[0].0 + 1.0, 21.0);
        assert_eq!(cracks.arms[0].path, decided);
    }

    fn listen_from(cracks: &mut Cracks, params: &params::Ice, audio: &params::Audio, from: f32, to: f32) {
        for frame in (from * 60.0) as u32..(to * 60.0) as u32 {
            cracks.update(frame as f32 / 60.0, params, audio);
        }
    }

    #[test]
    fn where_no_arm_can_grow_the_groan_holds() {
        let params = params::Ice {
            crack_interval: [20.0, 20.0],
            arm_length: [0.0, 0.0],
            ..Default::default()
        };
        let audio = params::Audio { groan_hold: 0.0, ..Default::default() };
        let (mut cracks, _) = lake(3);
        let (sounds, starts) = listen(&mut cracks, &params, &audio, 30.0);
        assert!(matches!(sounds[..], [(_, Sound::Groan { breaks: false, .. })]), "{sounds:?}");
        assert!(starts.is_empty() && cracks.arms.is_empty());
    }

    #[test]
    fn some_groans_hold_and_no_crack_follows_them() {
        let params = params::Ice { heal_time: 1e6, ..Default::default() };
        let audio = params::Audio::default();
        let (mut cracks, _) = lake(5);
        let (sounds, starts) = listen(&mut cracks, &params, &audio, 36_000.0);
        let count = |want| {
            sounds.iter().filter(|(_, s)| matches!(s, Sound::Groan { breaks, .. } if *breaks == want)).count()
        };
        let (broke, held) = (count(true), count(false));
        let share = held as f32 / (broke + held) as f32;
        assert!((share - audio.groan_hold).abs() < 0.08, "{held} of {}", broke + held);
        // Every crack follows a groan that breaks, and only those.
        assert!(starts.len() == broke || starts.len() + 1 == broke, "{} {broke}", starts.len());
        let breaking = sounds.iter().filter(|(_, s)| matches!(s, Sound::Groan { breaks: true, .. }));
        for ((t, start), (groaned, _)) in starts.iter().zip(breaking) {
            assert!((t - groaned - audio.groan_lead).abs() < 0.03, "{t} {groaned} {start}");
        }
    }

    #[test]
    fn a_growing_arm_is_followed_and_a_click_that_grows_none_snaps() {
        let (mut cracks, _) = lake(1);
        let params = params::Ice { max_arms: 1, ..quiet() };
        cracks.click(OUT, 0.0, &params);
        assert!(cracks.take_sounds().is_empty());
        let (mut runs, mut paused) = (0, false);
        for frame in 0..600 {
            let time = frame as f32 / 60.0;
            cracks.update(time, &params, &params::Audio::default());
            let Some(tip) = cracks.running(time, &params).next() else { break };
            assert!(tip.id != 0 && tip.legs >= params.star_legs[0] && tip.spread > 0.0, "{tip:?}");
            paused |= tip.speed == 0.0;
            runs = tip.runs;
        }
        assert!(paused && runs > 1);
        assert_eq!(cracks.running(10.0, &params).count(), 0);
        // The chain holds its one arm.
        cracks.click(OUT, 10.0, &params);
        assert_eq!(cracks.take_sounds(), vec![Sound::Snap { at: cracks.arms[0].nearest(OUT, 100.0, &params).unwrap().1 }]);
    }

    fn quiet() -> params::Ice {
        // No natural cracks within any test's run.
        params::Ice {
            crack_interval: [1e6, 1e6],
            ..Default::default()
        }
    }

    #[test]
    fn natural_cracks_are_rare_keep_clear_and_follow_the_seed() {
        let params = params::Ice {
            heal_time: 1e6,
            ..Default::default()
        };
        let starts = |seed| {
            let (mut cracks, tripod) = lake(seed);
            let kicks = run(&mut cracks, &params, 0.0, 1800.0);
            let starts: Vec<(f32, Vec2)> = kicks.iter().filter(|(_, k)| k.share == 1.0).map(|&(t, k)| (t, k.at)).collect();
            for arm in &cracks.arms {
                for &p in arm.path[1..].iter().chain(arm.star.iter().map(|s| &s.b)) {
                    assert!(clear(&cracks.sdf, tripod, p), "{p}");
                }
            }
            starts
        };
        let a = starts(3);
        let [lo, hi] = params.crack_interval;
        assert!(a[0].0 >= lo, "the first came at {}", a[0].0);
        assert!((1800.0 / hi) as usize <= a.len() && a.len() <= (1800.0 / lo) as usize + 1, "{}", a.len());
        for pair in a.windows(2) {
            let gap = pair[1].0 - pair[0].0;
            assert!(gap >= lo - 0.1 && gap <= hi + 0.1, "{gap}");
        }
        assert_eq!(a, starts(3));
        assert_ne!(a, starts(4));
    }

    #[test]
    fn no_cracks_at_the_start() {
        let (mut cracks, _) = lake(1);
        let params = params::Ice::default();
        assert!(run(&mut cracks, &params, 0.0, params.crack_interval[0] - 0.1).is_empty());
        assert!(cracks.arms.is_empty());
        let mut out = Vec::new();
        cracks.draw(10.0, &params::Palette::default(), &params, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn a_click_off_the_ice_does_nothing() {
        let (mut cracks, _) = lake(1);
        let params = quiet();
        // Far past the shore.
        assert!(!cracks.click(Vec2::new(500.0, 0.0), 1.0, &params));
        assert!(cracks.arms.is_empty() && cracks.take_kicks(MAX_KICKS).is_empty());
    }

    #[test]
    fn a_click_cracks_there_and_the_tip_runs_in_stutters() {
        let (mut cracks, _) = lake(1);
        let params = quiet();
        assert!(cracks.click(OUT, 1.0, &params));
        assert_eq!(cracks.take_kicks(MAX_KICKS), vec![Kick { at: OUT, share: 1.0, ring: 1.0 }]);
        assert_eq!(cracks.arms.len(), 1);
        let arm = &cracks.arms[0];
        assert_eq!(arm.path[0], OUT);
        let length = arm.length();
        assert!(length >= params.arm_length[0] * 0.5 && length <= params.arm_length[1] + 1e-3, "{length}");
        // The tip only moves on, and pauses on the way.
        let ages: Vec<f32> = (0..300).map(|i| i as f32 / 60.0).collect();
        let tips: Vec<f32> = ages.iter().map(|&a| arm.tip(a)).collect();
        assert_eq!(tips[0], 0.0);
        assert!(tips.windows(2).all(|w| w[1] >= w[0]));
        assert!((tips[299] - length).abs() < 1e-4, "{} of {length}", tips[299]);
        let still = tips.windows(2).filter(|w| w[1] == w[0] && w[1] < length).count();
        assert!(still > 0, "never paused");
        let restarts = arm.restarts.len();
        assert!(restarts >= 1);

        // A smaller kick at the tip each time it sets off again.
        let kicks = run(&mut cracks, &params, 1.0, 6.0);
        assert_eq!(kicks.len(), restarts);
        let arm = &cracks.arms[0];
        for (_, kick) in &kicks {
            assert_eq!((kick.share, kick.ring), (params.tip_kick, params.tip_ring));
            assert!(arm.nearest(kick.at, 100.0, &params).unwrap().0 < 1e-3);
        }
    }

    #[test]
    fn a_click_near_a_crack_branches_from_it() {
        let (mut cracks, _) = lake(1);
        // No burst, so the nearest point is on the arm.
        let params = params::Ice {
            star_legs: [0, 0],
            ..quiet()
        };
        cracks.click(OUT, 0.0, &params);
        run(&mut cracks, &params, 0.0, 5.0);
        let (on, along) = cracks.arms[0].point(2.0);
        let near = on + along.perp() * (params.chain_radius * 0.5);
        cracks.click(near, 5.0, &params);
        assert_eq!(cracks.arms.len(), 2);
        assert_eq!(cracks.chains.len(), 1);
        let branch = &cracks.arms[1];
        assert_eq!(branch.chain, cracks.arms[0].chain);
        // It starts on the first crack and heads off to the click's side.
        assert!(cracks.arms[0].nearest(branch.path[0], 100.0, &params).unwrap().0 < 1e-3);
        assert!((branch.path[0] - on).length() < 1e-3);
        let away = (branch.path[1] - branch.path[0]).normalize();
        assert!(along.perp_dot(away) > 0.0, "{away} from {along}");
        // Far away, a new chain.
        cracks.click(OUT + Vec2::new(0.0, 25.0), 6.0, &params);
        assert_eq!(cracks.chains.len(), 2);
    }

    #[test]
    fn a_crack_bursts_outward_all_round_its_start() {
        let params = params::Ice {
            star_legs: [6, 6],
            star_fork: 1.0,
            star_ring: 1.0,
            ..quiet()
        };
        for seed in 0..8 {
            let (mut cracks, _) = lake(seed);
            cracks.click(OUT, 0.0, &params);
            let star = &cracks.arms[0].star;
            // Legs leave the centre on every side.
            let mut headings: Vec<f32> = star.iter().filter(|s| s.a == OUT).map(|s| (s.b - OUT).to_angle()).collect();
            headings.sort_by(f32::total_cmp);
            assert_eq!(headings.len(), 6);
            let gaps = headings.windows(2).map(|w| w[1] - w[0]);
            let widest = gaps.fold(headings[0] + TAU - headings[headings.len() - 1], f32::max);
            assert!(widest < 3.2, "a gap of {widest}");
            // Forks and arcs stay near.
            for s in star {
                assert!(s.b.distance(OUT) <= params.star_length[1] * 1.6, "{}", s.b.distance(OUT));
                assert!(s.reach[1] > s.reach[0]);
            }
            // It spreads: nothing at first, part soon after, all of it later.
            let shown = |t: f32| {
                let mut out = Vec::new();
                cracks.draw(t, &params::Palette::default(), &params, &mut out);
                out.len()
            };
            assert_eq!(shown(0.0), 0);
            assert!(shown(0.05) > 0 && shown(0.05) < shown(3.0));
        }
        // A click on a leg's end branches from it.
        let (mut cracks, _) = lake(2);
        cracks.click(OUT, 0.0, &params);
        let end = cracks.arms[0]
            .star
            .iter()
            .map(|s| s.b)
            .max_by(|a, b| a.distance(OUT).total_cmp(&b.distance(OUT)))
            .unwrap();
        cracks.click(end, 3.0, &params);
        assert_eq!(cracks.chains.len(), 1);
        assert!(cracks.arms[1].path[0].distance(end) < 1e-3);
    }

    #[test]
    fn a_chain_refreezes_unless_it_is_added_to() {
        let (mut cracks, _) = lake(1);
        let params = quiet();
        let (heal, fade) = (params.heal_time, params.refreeze_fade);
        cracks.click(OUT, 0.0, &params);
        cracks.click(OUT + Vec2::new(0.0, 25.0), 0.0, &params);
        run(&mut cracks, &params, 0.0, 5.0);
        // Adding to the first at heal - 1 keeps it.
        let on = cracks.arms[0].point(1.0).0;
        cracks.click(on, heal - 1.0, &params);
        run(&mut cracks, &params, heal - 1.0, heal + fade + 1.0);
        assert_eq!(cracks.chains.len(), 1);
        assert!(cracks.arms.iter().all(|a| a.chain == cracks.chains[0].id));
        // Half way through its fade, it draws at half strength.
        let mut out = Vec::new();
        let even = params::Palette {
            crack_star: 1.0,
            ..Default::default()
        };
        cracks.draw(2.0 * heal - 1.0 + fade * 0.5, &even, &params, &mut out);
        assert!(!out.is_empty() && out.iter().all(|s| (s.intensity - 0.5).abs() < 0.01), "{}", out[0].intensity);
        run(&mut cracks, &params, heal + fade + 1.0, 2.0 * heal + fade + 1.0);
        assert!(cracks.chains.is_empty() && cracks.arms.is_empty());
    }

    #[test]
    fn the_cap_refreezes_the_oldest_first() {
        let (mut cracks, _) = lake(1);
        let params = params::Ice {
            max_arms: 6,
            ..quiet()
        };
        // Each click a new chain, far enough apart.
        let spots: Vec<Vec2> = (0..20).map(|i| Vec2::new(-14.0 + (i % 4) as f32 * 9.0, -40.0 + (i / 4) as f32 * 9.0)).collect();
        for (i, &at) in spots.iter().enumerate() {
            cracks.click(at, i as f32 * 0.1, &params);
            assert!(cracks.arms.len() <= 12, "{}", cracks.arms.len());
        }
        let time = 2.0;
        let live: Vec<&Chain> = cracks.chains.iter().filter(|c| !c.refreezing(time, &params)).collect();
        assert!(live.len() <= 6 && !live.is_empty());
        let newest = cracks.chains.iter().map(|c| c.touched).fold(0.0, f32::max);
        assert!(live.iter().any(|c| c.touched == newest));
        // Spamming one spot fills its chain, then only kicks.
        for i in 0..200 {
            assert!(cracks.click(OUT, 3.0 + i as f32 * 0.01, &params));
        }
        run(&mut cracks, &params, 3.0, 20.0);
        assert!(cracks.arms.len() <= 12, "{}", cracks.arms.len());
        let chain = cracks.arms.last().unwrap().chain;
        assert_eq!(cracks.arms.iter().filter(|a| a.chain == chain).count(), 6);
    }
}

//! Sound ([audio](../../docs/features/audio.md)): the `cpal` output stream,
//! started from the click that enters, and the channel that carries the wind,
//! the cracks and the rustles from the sim to the audio callback. The callback never locks,
//! allocates or blocks.

pub mod synth;

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use synth::Synth;
pub use synth::{Strike, StrikeKind, Tip};

use crate::params::Audio as Settings;
use crate::platform;

/// Growing arms heard at once; another is not heard until a slot frees.
pub const MAX_TIPS: usize = 8;
/// Cracks and rustles waiting for the callback at most.
const QUEUE: usize = 16;
/// `Settings` as words, for the atomics.
const WORDS: usize = size_of::<Settings>() / 4;

/// A lock-free queue for one producer and one consumer, which drops when full.
#[derive(Default)]
struct Strikes {
    slots: [[AtomicU32; 4]; QUEUE],
    /// Strikes ever pushed and ever popped.
    pushed: AtomicUsize,
    popped: AtomicUsize,
}

impl Strikes {
    fn push(&self, strike: Strike) -> bool {
        let pushed = self.pushed.load(Ordering::Relaxed);
        if pushed.wrapping_sub(self.popped.load(Ordering::Acquire)) >= QUEUE {
            return false;
        }
        let kind = match strike.kind {
            StrikeKind::Snap => 0.0,
            StrikeKind::Groan { breaks: false } => 1.0,
            StrikeKind::Groan { breaks: true } => 2.0,
            StrikeKind::Rustle => 3.0,
        };
        let words = [kind, strike.pan, strike.distance, strike.strength].map(f32::to_bits);
        for (slot, word) in self.slots[pushed % QUEUE].iter().zip(words) {
            slot.store(word, Ordering::Relaxed);
        }
        self.pushed.store(pushed.wrapping_add(1), Ordering::Release);
        true
    }

    fn pop(&self) -> Option<Strike> {
        let popped = self.popped.load(Ordering::Relaxed);
        if popped == self.pushed.load(Ordering::Acquire) {
            return None;
        }
        let [kind, pan, distance, strength] =
            std::array::from_fn(|i| f32::from_bits(self.slots[popped % QUEUE][i].load(Ordering::Relaxed)));
        self.popped.store(popped.wrapping_add(1), Ordering::Release);
        let kind = match kind as u32 {
            0 => StrikeKind::Snap,
            3 => StrikeKind::Rustle,
            k => StrikeKind::Groan { breaks: k == 2 },
        };
        Some(Strike { kind, pan, distance, strength })
    }
}

/// A `Tip` in atomics: its id, then pan, distance, speed, legs, spread, runs.
#[derive(Default)]
struct Slot {
    id: AtomicU32,
    words: [AtomicU32; 6],
}

impl Slot {
    /// The id goes last, so a new arm is never seen with the old one's words.
    fn store(&self, tip: &Tip) {
        let words = [
            tip.pan.to_bits(),
            tip.distance.to_bits(),
            tip.speed.to_bits(),
            tip.legs,
            tip.spread.to_bits(),
            tip.runs,
        ];
        for (slot, word) in self.words.iter().zip(words) {
            slot.store(word, Ordering::Relaxed);
        }
        self.id.store(tip.id, Ordering::Release);
    }

    fn load(&self) -> Tip {
        let id = self.id.load(Ordering::Acquire);
        let [pan, distance, speed, legs, spread, runs] =
            std::array::from_fn(|i| self.words[i].load(Ordering::Relaxed));
        Tip {
            id,
            pan: f32::from_bits(pan),
            distance: f32::from_bits(distance),
            speed: f32::from_bits(speed),
            legs,
            spread: f32::from_bits(spread),
            runs,
        }
    }
}

/// The growing arms. An arm keeps its slot until it stops growing.
#[derive(Default)]
struct Tips([Slot; MAX_TIPS]);

impl Tips {
    /// This frame's arms, oldest first; only the app's thread calls this.
    fn write(&self, tips: &[Tip]) {
        let mut taken = [false; MAX_TIPS];
        let mut held = Vec::with_capacity(MAX_TIPS);
        for (slot, taken) in self.0.iter().zip(&mut taken) {
            let id = slot.id.load(Ordering::Relaxed);
            if let Some(tip) = tips.iter().find(|t| id != 0 && t.id == id) {
                slot.store(tip);
                held.push(id);
                *taken = true;
            }
        }
        let mut new = tips.iter().filter(|t| !held.contains(&t.id));
        for (slot, _) in self.0.iter().zip(taken).filter(|(_, taken)| !taken) {
            match new.next() {
                Some(tip) => slot.store(tip),
                None => slot.id.store(0, Ordering::Release),
            }
        }
    }
}

/// What the app tells the callback. A change of settings may be seen half
/// done for one buffer, which the synth takes in its stride.
struct Channel {
    /// Wind speed at the tripod, m/s, as bits.
    wind: AtomicU32,
    muted: AtomicBool,
    settings: [AtomicU32; WORDS],
    strikes: Strikes,
    tips: Tips,
}

impl Channel {
    fn new(settings: &Settings, muted: bool) -> Self {
        let words: [u32; WORDS] = bytemuck::cast(*settings);
        Self {
            wind: AtomicU32::new(0),
            muted: AtomicBool::new(muted),
            settings: words.map(AtomicU32::new),
            strikes: Strikes::default(),
            tips: Tips::default(),
        }
    }

    fn set_settings(&self, settings: &Settings) {
        let words: [u32; WORDS] = bytemuck::cast(*settings);
        for (slot, word) in self.settings.iter().zip(words) {
            slot.store(word, Ordering::Relaxed);
        }
    }

    /// This frame's news from the app.
    fn update(&self, settings: &Settings, wind: Option<f32>, strikes: &[Strike], tips: &[Tip]) {
        self.set_settings(settings);
        if let Some(wind) = wind {
            self.wind.store(wind.to_bits(), Ordering::Relaxed);
        }
        self.tips.write(tips);
        for &strike in strikes {
            if !self.strikes.push(strike) {
                log::debug!("audio: crack dropped, the queue is full");
            }
        }
    }

    /// In the callback: hand everything new to the synth.
    fn feed(&self, synth: &mut Synth) {
        let words: [u32; WORDS] = std::array::from_fn(|i| self.settings[i].load(Ordering::Relaxed));
        synth.set(
            bytemuck::cast(words),
            f32::from_bits(self.wind.load(Ordering::Relaxed)),
            self.muted.load(Ordering::Relaxed),
        );
        for (i, slot) in self.tips.0.iter().enumerate() {
            synth.tip(i, slot.load());
        }
        while let Some(strike) = self.strikes.pop() {
            synth.strike(strike);
        }
    }
}

/// The same sound without a device, rendered as fast as it's asked for: the
/// headless run's WAV.
pub struct Offline {
    channel: Channel,
    synth: Synth,
}

impl Offline {
    pub fn new(sample_rate: u32, settings: &Settings, seed: u32) -> Self {
        Self {
            channel: Channel::new(settings, false),
            synth: Synth::new(sample_rate, *settings, seed),
        }
    }

    /// Take this frame's news, as `Audio::update` does, and append the next
    /// `samples` stereo samples to `out`.
    pub fn render(
        &mut self,
        settings: &Settings,
        wind: Option<f32>,
        strikes: &[Strike],
        tips: &[Tip],
        samples: usize,
        out: &mut Vec<[f32; 2]>,
    ) {
        self.channel.update(settings, wind, strikes, tips);
        self.channel.feed(&mut self.synth);
        out.extend((0..samples).map(|_| self.synth.next_sample()));
    }
}

/// A running stream. Dropping it stops the sound.
pub struct Audio {
    channel: Arc<Channel>,
    _stream: Rc<cpal::Stream>,
}

impl Audio {
    /// Open the default output and start playing. Call it inside the input
    /// event: browsers only let sound start from a user gesture. Without a
    /// device, or if the stream fails, this logs why and returns `None`.
    pub fn start(settings: &Settings, muted: bool, seed: u32) -> Option<Self> {
        match Self::open(settings, muted, seed) {
            Ok(audio) => Some(audio),
            Err(e) => {
                log::warn!("no sound: {e}");
                None
            }
        }
    }

    fn open(settings: &Settings, muted: bool, seed: u32) -> Result<Self, String> {
        let device = cpal::default_host().default_output_device().ok_or("no output device")?;
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        // The device's own channels: left and right go to the first two, or
        // are mixed into one.
        let channels = supported.channels();
        let config = cpal::StreamConfig {
            channels,
            sample_rate: supported.sample_rate(),
            buffer_size: platform::audio_buffer_size(settings.web_buffer_frames),
        };
        let channel = Arc::new(Channel::new(settings, muted));
        let from_app = channel.clone();
        let mut synth = Synth::new(config.sample_rate, *settings, seed);
        let width = usize::from(channels.max(1));
        let stream = device
            .build_output_stream(
                config,
                move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                    from_app.feed(&mut synth);
                    for frame in data.chunks_mut(width) {
                        let [left, right] = synth.next_sample();
                        match frame {
                            [mono] => *mono = 0.5 * (left + right),
                            [l, r, rest @ ..] => {
                                (*l, *r) = (left, right);
                                rest.fill(0.0);
                            }
                            [] => {}
                        }
                    }
                },
                |e| log::warn!("audio: {e}"),
                None,
            )
            .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        log::info!(
            "audio: {} Hz, {channels} channels, buffer {:?} ({:?})",
            config.sample_rate,
            stream.buffer_size().ok(),
            config.buffer_size,
        );
        let stream = Rc::new(stream);
        // A hidden tab goes quiet; a no-op on the desktop.
        let hidden = Rc::downgrade(&stream);
        platform::on_visibility_change(move |visible| {
            if let Some(stream) = hidden.upgrade() {
                let done = if visible { stream.play() } else { stream.pause() };
                if let Err(e) = done {
                    log::warn!("audio: {e}");
                }
            }
        });
        Ok(Self { channel, _stream: stream })
    }

    /// This frame's news. `wind` is `None` until the first readback arrives.
    pub fn update(&self, settings: &Settings, wind: Option<f32>, strikes: &[Strike], tips: &[Tip]) {
        self.channel.update(settings, wind, strikes, tips);
    }

    /// Nothing is being drawn, so no more `update`s are coming: let go of the
    /// growing arms, or the callback would crackle on at their last tips.
    pub fn hush(&self) {
        self.channel.tips.write(&[]);
    }

    pub fn set_muted(&self, muted: bool) {
        self.channel.muted.store(muted, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strike(distance: f32) -> Strike {
        Strike { kind: StrikeKind::Groan { breaks: true }, pan: 0.5, distance, strength: 1.0 }
    }

    #[test]
    fn an_arm_keeps_its_slot_while_it_grows() {
        let tips = Tips::default();
        let tip = |id| Tip { id, pan: 0.1, distance: 2.0, speed: 20.0, legs: 5, spread: 0.2, runs: 1 };
        let ids = |tips: &Tips| tips.0.each_ref().map(|s| s.load().id);
        tips.write(&[tip(1), tip(2)]);
        assert_eq!(ids(&tips), [1, 2, 0, 0, 0, 0, 0, 0]);
        assert_eq!(tips.0[1].load(), tip(2));
        tips.write(&[tip(2), tip(3)]);
        assert_eq!(ids(&tips), [3, 2, 0, 0, 0, 0, 0, 0]);
        let many: Vec<Tip> = (2..20).map(tip).collect();
        tips.write(&many);
        assert_eq!(ids(&tips), [3, 2, 4, 5, 6, 7, 8, 9]);
        tips.write(&[]);
        assert_eq!(ids(&tips), [0; MAX_TIPS]);
    }

    #[test]
    fn a_full_queue_drops_rather_than_blocks() {
        let queue = Strikes::default();
        for i in 0..QUEUE {
            assert!(queue.push(strike(i as f32)));
        }
        assert!(!queue.push(strike(99.0)));
        assert_eq!(queue.pop(), Some(strike(0.0)));
        assert!(queue.push(strike(100.0)));
        let rest: Vec<f32> = std::iter::from_fn(|| queue.pop()).map(|s| s.distance).collect();
        assert_eq!(rest.len(), QUEUE);
        assert_eq!((rest[0], rest[QUEUE - 1]), (1.0, 100.0));
    }

    #[test]
    fn settings_cross_the_channel() {
        let settings = Settings { master: 0.123, max_groans: 3, ..Default::default() };
        let channel = Channel::new(&Settings::default(), false);
        channel.set_settings(&settings);
        let words: [u32; WORDS] = std::array::from_fn(|i| channel.settings[i].load(Ordering::Relaxed));
        assert_eq!(bytemuck::cast::<_, Settings>(words), settings);
    }
}

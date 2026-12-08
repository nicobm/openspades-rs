//! A tiny deterministic synthesizer for game sounds.
//!
//! Sounds are built from white noise shaped by one-pole filters, plus sine
//! "thumps". Every generator is deterministic (fixed-seed xorshift), so tests
//! and replays are stable. The result is intentionally synthetic/retro; it is
//! placeholder audio that needs no assets.

pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sfx {
    RifleShot,
    SmgShot,
    ShotgunShot,
    Footstep,
    BlockPlace,
    BlockDestroy,
    UiClick,
    Hit,
    Headshot,
    Explosion,
    Reload,
}

impl Sfx {
    pub const ALL: [Sfx; 11] = [
        Sfx::RifleShot,
        Sfx::SmgShot,
        Sfx::ShotgunShot,
        Sfx::Footstep,
        Sfx::BlockPlace,
        Sfx::BlockDestroy,
        Sfx::UiClick,
        Sfx::Hit,
        Sfx::Headshot,
        Sfx::Explosion,
        Sfx::Reload,
    ];
}

/// Mono f32 samples in `[-1, 1]`.
#[derive(Debug, Clone, PartialEq)]
pub struct SampleBuffer {
    pub sample_rate: u32,
    pub samples: Vec<f32>,
}

impl SampleBuffer {
    pub fn duration_seconds(&self) -> f32 {
        self.samples.len() as f32 / self.sample_rate as f32
    }

    pub fn peak(&self) -> f32 {
        self.samples.iter().fold(0.0f32, |acc, s| acc.max(s.abs()))
    }

    pub fn rms(&self) -> f32 {
        if self.samples.is_empty() {
            return 0.0;
        }
        let sum: f32 = self.samples.iter().map(|s| s * s).sum();
        (sum / self.samples.len() as f32).sqrt()
    }
}

/// Deterministic xorshift32 noise.
struct Noise(u32);

impl Noise {
    fn new(seed: u32) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

/// One-pole low-pass filter.
struct LowPass {
    value: f32,
    coefficient: f32,
}

impl LowPass {
    fn new(coefficient: f32) -> Self {
        Self {
            value: 0.0,
            coefficient: coefficient.clamp(0.0, 1.0),
        }
    }

    fn process(&mut self, input: f32) -> f32 {
        self.value += self.coefficient * (input - self.value);
        self.value
    }
}

fn normalize(samples: &mut [f32], peak: f32) {
    let current = samples.iter().fold(0.0f32, |acc, s| acc.max(s.abs()));
    if current > 0.0 {
        let gain = peak / current;
        for sample in samples {
            *sample = (*sample * gain).clamp(-1.0, 1.0);
        }
    }
}

fn fade_out(samples: &mut [f32], seconds: f32, sample_rate: u32) {
    let count = ((seconds * sample_rate as f32) as usize).min(samples.len());
    if count == 0 {
        return;
    }
    let start = samples.len() - count;
    for (i, sample) in samples[start..].iter_mut().enumerate() {
        *sample *= 1.0 - i as f32 / count as f32;
    }
}

/// Generates one sound at the given sample rate.
pub fn generate(sfx: Sfx, sample_rate: u32) -> SampleBuffer {
    let sample_rate = sample_rate.max(1);
    let mut samples = match sfx {
        Sfx::RifleShot => gunshot(sample_rate, 0.20, 42.0, 0.35, 120.0, 18.0, 0.55),
        Sfx::SmgShot => gunshot(sample_rate, 0.13, 55.0, 0.55, 150.0, 26.0, 0.35),
        Sfx::ShotgunShot => gunshot(sample_rate, 0.32, 22.0, 0.18, 85.0, 12.0, 0.75),
        Sfx::Footstep => footstep(sample_rate, 0.09, 0.08, 45.0),
        Sfx::BlockPlace => impact(sample_rate, 0.07, 0.5, 700.0, 38.0),
        Sfx::BlockDestroy => impact(sample_rate, 0.14, 0.2, 300.0, 26.0),
        Sfx::UiClick => tone(sample_rate, 0.035, 1400.0, 55.0, 0.35),
        Sfx::Hit => impact(sample_rate, 0.10, 0.25, 220.0, 30.0),
        Sfx::Headshot => bell(sample_rate, 0.18, 1800.0, 900.0, 18.0),
        Sfx::Explosion => explosion(sample_rate, 0.65),
        Sfx::Reload => reload(sample_rate),
    };
    fade_out(&mut samples, 0.005, sample_rate);
    normalize(&mut samples, 0.85);
    SampleBuffer {
        sample_rate,
        samples,
    }
}

fn gunshot(
    sample_rate: u32,
    duration: f32,
    decay: f32,
    brightness: f32,
    thump_hz: f32,
    thump_decay: f32,
    thump_mix: f32,
) -> Vec<f32> {
    let count = (duration * sample_rate as f32) as usize;
    let mut out = Vec::with_capacity(count);
    let mut noise = Noise::new(0x51F0_0001);
    // Brighter guns get a higher low-pass coefficient (less filtering).
    let mut low = LowPass::new(brightness);
    let mut high_state = 0.0f32;
    for i in 0..count {
        let t = i as f32 / sample_rate as f32;
        let raw = noise.next();
        let filtered = low.process(raw);
        // A simple high-pass term gives the "crack".
        high_state += 0.08 * (filtered - high_state);
        let crack = filtered - high_state;
        let env = (-t * decay).exp();
        let thump = (std::f32::consts::TAU * thump_hz * t).sin() * (-t * thump_decay).exp();
        out.push(crack * env + thump * thump_mix * env);
    }
    out
}

fn footstep(sample_rate: u32, duration: f32, cutoff: f32, decay: f32) -> Vec<f32> {
    let count = (duration * sample_rate as f32) as usize;
    let mut out = Vec::with_capacity(count);
    let mut noise = Noise::new(0x1234_5678);
    let mut low = LowPass::new(cutoff);
    let mut high_state = 0.0f32;
    for i in 0..count {
        let t = i as f32 / sample_rate as f32;
        let filtered = low.process(noise.next());
        high_state += 0.25 * (filtered - high_state);
        let env = (-t * decay).exp();
        out.push((filtered - high_state) * env);
    }
    out
}

fn impact(sample_rate: u32, duration: f32, cutoff: f32, thump_hz: f32, decay: f32) -> Vec<f32> {
    let count = (duration * sample_rate as f32) as usize;
    let mut out = Vec::with_capacity(count);
    let mut noise = Noise::new(0xCAFE_BABE);
    let mut low = LowPass::new(cutoff);
    for i in 0..count {
        let t = i as f32 / sample_rate as f32;
        let env = (-t * decay).exp();
        let thump = (std::f32::consts::TAU * thump_hz * t).sin() * (-t * decay * 1.4).exp();
        out.push(low.process(noise.next()) * env + thump * 0.6);
    }
    out
}

fn tone(sample_rate: u32, duration: f32, hz: f32, decay: f32, amplitude: f32) -> Vec<f32> {
    let count = (duration * sample_rate as f32) as usize;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let t = i as f32 / sample_rate as f32;
        out.push((std::f32::consts::TAU * hz * t).sin() * (-t * decay).exp() * amplitude);
    }
    out
}

fn bell(sample_rate: u32, duration: f32, hz1: f32, hz2: f32, decay: f32) -> Vec<f32> {
    let count = (duration * sample_rate as f32) as usize;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let t = i as f32 / sample_rate as f32;
        let env = (-t * decay).exp();
        let a = (std::f32::consts::TAU * hz1 * t).sin();
        let b = (std::f32::consts::TAU * hz2 * t).sin() * 0.6;
        out.push((a + b) * env);
    }
    out
}

fn explosion(sample_rate: u32, duration: f32) -> Vec<f32> {
    let count = (duration * sample_rate as f32) as usize;
    let mut out = Vec::with_capacity(count);
    let mut noise = Noise::new(0xB00D_0001);
    let mut low = LowPass::new(0.02);
    for i in 0..count {
        let t = i as f32 / sample_rate as f32;
        let env = (-t * 5.0).exp();
        let boom = (std::f32::consts::TAU * 55.0 * t).sin() * (-t * 6.0).exp();
        let rumble = low.process(noise.next());
        out.push((rumble * 1.4 + boom * 0.8) * env);
    }
    out
}

fn reload(sample_rate: u32) -> Vec<f32> {
    // Two mechanical clicks separated by a short pause.
    let mut out = impact(sample_rate, 0.045, 0.9, 900.0, 70.0);
    let gap = (0.09 * sample_rate as f32) as usize;
    out.extend(std::iter::repeat_n(0.0, gap));
    out.extend(impact(sample_rate, 0.055, 0.7, 650.0, 60.0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_is_non_silent_and_bounded() {
        for sfx in Sfx::ALL {
            let buffer = generate(sfx, DEFAULT_SAMPLE_RATE);
            assert!(!buffer.samples.is_empty(), "{sfx:?} is empty");
            assert!(buffer.peak() > 0.1, "{sfx:?} is too quiet");
            assert!(buffer.peak() <= 1.0, "{sfx:?} clips");
            assert!(buffer.rms() > 0.001, "{sfx:?} is effectively silent");
            assert!(
                buffer.duration_seconds() > 0.01,
                "{sfx:?} is too short"
            );
        }
    }

    #[test]
    fn generation_is_deterministic() {
        for sfx in Sfx::ALL {
            let a = generate(sfx, DEFAULT_SAMPLE_RATE);
            let b = generate(sfx, DEFAULT_SAMPLE_RATE);
            assert_eq!(a, b);
        }
    }

    #[test]
    fn sample_rate_is_respected() {
        let buffer = generate(Sfx::UiClick, 22_050);
        assert_eq!(buffer.sample_rate, 22_050);
        assert_eq!(
            buffer.samples.len(),
            (0.035f32 * 22_050.0) as usize,
            "duration changes with the sample rate"
        );
    }

    #[test]
    fn weapons_have_different_profiles() {
        let rifle = generate(Sfx::RifleShot, DEFAULT_SAMPLE_RATE);
        let smg = generate(Sfx::SmgShot, DEFAULT_SAMPLE_RATE);
        let shotgun = generate(Sfx::ShotgunShot, DEFAULT_SAMPLE_RATE);
        assert!(rifle.duration_seconds() < shotgun.duration_seconds());
        assert!(smg.duration_seconds() < rifle.duration_seconds());
    }
}

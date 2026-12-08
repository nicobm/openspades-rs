//! Software mixer.
//!
//! Takes the mono buffers produced by [`crate::synth`], resamples them to the
//! output rate, applies gain/pan and mixes active voices into stereo frames.
//! It has no dependency on an audio backend, so it is fully unit-testable.

use std::sync::Arc;

use crate::synth::SampleBuffer;

#[derive(Debug, Clone)]
struct Voice {
    buffer: Arc<SampleBuffer>,
    /// Position in source samples (fractional for resampling).
    position: f64,
    /// Source samples advanced per output sample.
    step: f64,
    left: f32,
    right: f32,
}

#[derive(Debug)]
pub struct Mixer {
    sample_rate: u32,
    voices: Vec<Voice>,
}

impl Mixer {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: sample_rate.max(1),
            voices: Vec::new(),
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn active_voices(&self) -> usize {
        self.voices.len()
    }

    /// Starts a voice. `gain` is linear, `pan` is `-1` (left) to `1` (right).
    pub fn play(&mut self, buffer: Arc<SampleBuffer>, gain: f32, pan: f32) {
        if buffer.samples.is_empty() || gain <= 0.0 {
            return;
        }
        let pan = pan.clamp(-1.0, 1.0);
        let angle = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
        let left = angle.cos() * gain;
        let right = angle.sin() * gain;
        let step = buffer.sample_rate as f64 / self.sample_rate as f64;
        self.voices.push(Voice {
            buffer,
            position: 0.0,
            step,
            left,
            right,
        });
    }

    /// Stops every active voice.
    pub fn clear(&mut self) {
        self.voices.clear();
    }

    /// Renders `left.len()` frames. `right` must have the same length.
    pub fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        debug_assert_eq!(left.len(), right.len());
        left.fill(0.0);
        right.fill(0.0);

        for voice in &mut self.voices {
            let samples = &voice.buffer.samples;
            let len = samples.len();
            for frame in 0..left.len() {
                if voice.position >= len as f64 {
                    break;
                }
                let index = voice.position as usize;
                let frac = (voice.position - index as f64) as f32;
                let a = samples[index];
                let b = if index + 1 < len {
                    samples[index + 1]
                } else {
                    a
                };
                let sample = a + (b - a) * frac;
                left[frame] += sample * voice.left;
                right[frame] += sample * voice.right;
                voice.position += voice.step;
            }
        }

        for sample in left.iter_mut().chain(right.iter_mut()) {
            *sample = sample.clamp(-1.0, 1.0);
        }

        // Reclaim finished voices.
        self.voices.retain(|voice| {
            voice.position < voice.buffer.samples.len() as f64
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::{generate, Sfx};

    fn tone(sample_rate: u32, samples: usize) -> SampleBuffer {
        SampleBuffer {
            sample_rate,
            samples: (0..samples)
                .map(|i| ((i as f32 * 0.1).sin()) * 0.5)
                .collect(),
        }
    }

    #[test]
    fn mixes_one_voice() {
        let mut mixer = Mixer::new(48_000);
        mixer.play(Arc::new(tone(48_000, 100)), 1.0, 0.0);
        let mut l = vec![0.0; 64];
        let mut r = vec![0.0; 64];
        mixer.render(&mut l, &mut r);
        assert!(l.iter().any(|s| *s != 0.0));
        assert_eq!(mixer.active_voices(), 1);
    }

    #[test]
    fn finishes_and_reclaims_voices() {
        let mut mixer = Mixer::new(48_000);
        mixer.play(Arc::new(tone(48_000, 10)), 1.0, 0.0);
        let mut l = vec![0.0; 64];
        let mut r = vec![0.0; 64];
        mixer.render(&mut l, &mut r);
        assert_eq!(mixer.active_voices(), 0);
    }

    #[test]
    fn pan_routes_energy() {
        let mut mixer = Mixer::new(48_000);
        mixer.play(Arc::new(generate(Sfx::UiClick, 48_000)), 1.0, -1.0);
        let mut l = vec![0.0; 2048];
        let mut r = vec![0.0; 2048];
        mixer.render(&mut l, &mut r);
        let energy = |v: &[f32]| v.iter().map(|s| s * s).sum::<f32>();
        assert!(energy(&l) > energy(&r) * 10.0 + 1e-6);
    }

    #[test]
    fn resamples_lower_rate_source() {
        let mut mixer = Mixer::new(48_000);
        mixer.play(Arc::new(tone(24_000, 10)), 1.0, 0.0);
        let mut l = vec![0.0; 20];
        let mut r = vec![0.0; 20];
        mixer.render(&mut l, &mut r);
        // 10 samples at 24 kHz last ~20 output samples at 48 kHz.
        assert!(l.iter().filter(|s| s.abs() > 0.0).count() > 10);
    }

    #[test]
    fn ignores_silent_and_empty_voices() {
        let mut mixer = Mixer::new(48_000);
        mixer.play(Arc::new(SampleBuffer { sample_rate: 48_000, samples: vec![] }), 1.0, 0.0);
        mixer.play(Arc::new(tone(48_000, 10)), 0.0, 0.0);
        assert_eq!(mixer.active_voices(), 0);
    }
}

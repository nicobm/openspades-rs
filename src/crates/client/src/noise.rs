//! Port of `Sources/Client/NoiseSampler.*`.
//!
//! Two 1-D coherent noise samplers used for camera shake / weapon sway. Both
//! use 1024 random table entries and wrap with a power-of-two mask.

use osp_core::math::{mix_f32, sample_random_float, smooth_step};

const TABLE_SIZE: usize = 1024;

#[derive(Debug, Clone)]
pub struct GradientCoherentNoiseSampler1D {
    derivatives: Vec<f32>,
}

impl Default for GradientCoherentNoiseSampler1D {
    fn default() -> Self {
        Self::new()
    }
}

impl GradientCoherentNoiseSampler1D {
    pub fn new() -> Self {
        let derivatives = (0..TABLE_SIZE)
            .map(|_| (sample_random_float() - sample_random_float()) * 4.0)
            .collect();
        Self { derivatives }
    }

    pub fn sample(&self, x: f32) -> f32 {
        let len = self.derivatives.len() as f32;
        let mut x = x / len;
        x -= x.floor();
        x *= len;

        let int_coord = x.floor();
        let frac_coord = x - int_coord;
        let int_coord = int_coord as i32;

        let mask = (self.derivatives.len() - 1) as i32;
        let d1 = self.derivatives[(int_coord & mask) as usize];
        let d2 = self.derivatives[((int_coord + 1) & mask) as usize];

        (d1 * (1.0 - frac_coord) - d2 * frac_coord) * frac_coord * (1.0 - frac_coord)
    }
}

#[derive(Debug, Clone)]
pub struct CoherentNoiseSampler1D {
    values: Vec<f32>,
    gcns: GradientCoherentNoiseSampler1D,
}

impl Default for CoherentNoiseSampler1D {
    fn default() -> Self {
        Self::new()
    }
}

impl CoherentNoiseSampler1D {
    pub fn new() -> Self {
        let values = (0..TABLE_SIZE)
            .map(|_| sample_random_float() - sample_random_float())
            .collect();
        Self {
            values,
            gcns: GradientCoherentNoiseSampler1D::new(),
        }
    }

    pub fn sample(&self, x: f32) -> f32 {
        let len = self.values.len() as f32;
        let mut x = x / len;
        x -= x.floor();
        x *= len;

        let int_coord = x.floor();
        let frac_coord = x - int_coord;
        let int_coord = int_coord as i32;

        let mask = (self.values.len() - 1) as i32;
        let v1 = self.values[(int_coord & mask) as usize];
        let v2 = self.values[((int_coord + 1) & mask) as usize];

        mix_f32(v1, v2, smooth_step(frac_coord)) + self.gcns.sample(x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradient_noise_is_bounded_and_continuous() {
        let noise = GradientCoherentNoiseSampler1D::new();
        let mut prev = noise.sample(0.0);
        // Walk the whole table (and wrap around once) in small steps. A large
        // step can legitimately change the value by more than one because the
        // derivative table is random.
        for i in 1..=10250 {
            let x = i as f32 * 0.1;
            let v = noise.sample(x);
            assert!(v.is_finite());
            assert!((v - prev).abs() < 0.5);
            prev = v;
        }
    }

    #[test]
    fn coherent_noise_is_finite() {
        let noise = CoherentNoiseSampler1D::new();
        for i in 0..1000 {
            assert!(noise.sample(i as f32).is_finite());
        }
    }
}

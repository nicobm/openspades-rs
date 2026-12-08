//! Port of `Sources/Client/Tracer.h` / `Tracer.cpp`.
//!
//! A tracer is a short-lived bullet streak. The original stores the image and
//! renders a camera-facing long sprite; this port keeps the trajectory, the
//! shutter-derived visible length and the timing, and exposes the visible
//! segment so the renderer can draw it.

use osp_core::math::{Vector3, Vector4, sample_random_float};

/// Over how long the visible streak may be spread at spawn.
pub const MAX_TIME_SPREAD: f32 = 1.0 / 60.0;
/// Camera shutter time used to turn bullet velocity into streak length.
pub const SHUTTER_TIME: f32 = 1.0 / 100.0;
/// Native tracer tint (the renderer turns this into a premultiplied colour).
pub const TRACER_COLOR: Vector4 = Vector4::make(1.0, 0.6, 0.2, 1.0);

#[derive(Debug, Clone, Copy)]
pub struct Tracer {
    start: Vector3,
    end: Vector3,
    dir: Vector3,
    length: f32,
    cur_distance: f32,
    visible_length: f32,
    velocity: f32,
    first_update: bool,
    color: Vector4,
}

impl Tracer {
    /// Deterministic constructor: the streak starts one visible length behind
    /// the muzzle.
    pub fn new(start: Vector3, end: Vector3, bullet_velocity: f32) -> Self {
        let delta = end - start;
        let visible_length = SHUTTER_TIME * bullet_velocity;
        Self {
            start,
            end,
            dir: delta.normalize(),
            length: delta.length(),
            cur_distance: -visible_length,
            visible_length,
            velocity: bullet_velocity,
            first_update: true,
            color: TRACER_COLOR,
        }
    }

    /// Constructor matching the original spawn jitter: the starting position
    /// is randomly spread over the shutter interval, but the tracer is always
    /// visible for at least one frame.
    pub fn with_random_offset(start: Vector3, end: Vector3, bullet_velocity: f32) -> Self {
        let mut tracer = Self::new(start, end, bullet_velocity);
        let spread = (tracer.length + tracer.visible_length)
            .min(MAX_TIME_SPREAD * sample_random_float() * bullet_velocity);
        tracer.cur_distance += spread;
        tracer
    }

    /// Advances the streak. Returns `false` once it passed the end point.
    pub fn update(&mut self, dt: f32) -> bool {
        if !self.first_update {
            self.cur_distance += dt * self.velocity;
            if self.cur_distance > self.length {
                return false;
            }
        }
        self.first_update = false;
        true
    }

    /// The part of the streak that is currently inside the bullet path, if
    /// any. The renderer draws from the first to the second point.
    pub fn visible_segment(&self) -> Option<(Vector3, Vector3)> {
        let start = self.cur_distance.max(0.0);
        let end = (self.cur_distance + self.visible_length).min(self.length);
        if start >= end {
            return None;
        }
        Some((self.start + self.dir * start, self.start + self.dir * end))
    }

    pub fn start(&self) -> Vector3 {
        self.start
    }

    pub fn end(&self) -> Vector3 {
        self.end
    }

    pub fn direction(&self) -> Vector3 {
        self.dir
    }

    pub fn length(&self) -> f32 {
        self.length
    }

    pub fn visible_length(&self) -> f32 {
        self.visible_length
    }

    pub fn distance(&self) -> f32 {
        self.cur_distance
    }

    pub fn velocity(&self) -> f32 {
        self.velocity
    }

    pub fn color(&self) -> Vector4 {
        self.color
    }

    pub fn set_color(&mut self, color: Vector4) {
        self.color = color;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracer_keeps_its_endpoints_and_expires() {
        let start = Vector3::make(1.0, 2.0, -3.0);
        let end = Vector3::make(11.0, 2.0, -3.0);
        let mut tracer = Tracer::new(start, end, 100.0);

        assert_eq!(tracer.start(), start);
        assert_eq!(tracer.end(), end);
        assert!((tracer.length() - 10.0).abs() < 1e-6);
        assert!((tracer.visible_length() - 1.0).abs() < 1e-6);
        assert_eq!(tracer.color().x, 1.0);
        assert_eq!(tracer.color().y, 0.6);

        // The first update only clears the spawn frame; the streak starts one
        // visible length behind the muzzle.
        assert!(tracer.update(1.0 / 60.0));
        assert!(tracer.update(1.0 / 60.0));
        assert!(tracer.visible_segment().is_some());

        let mut alive = true;
        let mut frames = 0;
        while alive {
            alive = tracer.update(1.0 / 60.0);
            frames += 1;
            assert!(frames < 60, "tracer never expired");
        }
        assert!(frames > 5);
        assert!(tracer.distance() > tracer.length());
    }
}

//! Pure 3D spatialization for procedural sounds.
//!
//! The renderer's camera and the game world use the same right-handed,
//! Z-up coordinate system as [`osp_core::math`], so this module needs no
//! platform or audio-backend state: it turns a listener and a world-space
//! source into the `(gain, pan)` pair the [`crate::Mixer`] expects.
//!
//! The pan law is equal-power: the same `gain` reaches both ears in total
//! energy (`left² + right² == gain²`) wherever the source sits, which keeps
//! a sound's loudness steady as it crosses the stereo field.

use osp_core::math::Vector3;

/// Distance at which a source starts to lose energy.
pub const REFERENCE_DISTANCE: f32 = 1.0;

/// Below this distance the source direction is too short to be reliable.
const PAN_EPSILON: f32 = 1e-4;

/// Smooth fade band at the edge of the audible range, as a fraction of
/// `max_distance`. Keeps a source from clicking off at the boundary.
const FADE_START: f32 = 0.8;

/// A point of view: where the ears are and which way the head faces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Listener {
    /// World-space ear position (the local player's eye).
    pub position: Vector3,
    /// Normalized look direction. Need not be normalized; it is normalized
    /// internally, and a degenerate value simply disables panning.
    pub forward: Vector3,
    /// World up, usually `(0, 0, 1)`.
    pub up: Vector3,
}

impl Listener {
    /// Creates a listener. The vectors are sanitized by [`spatialize`].
    pub const fn new(position: Vector3, forward: Vector3, up: Vector3) -> Self {
        Self {
            position,
            forward,
            up,
        }
    }

    /// The listener's right axis: `forward × up`, the same convention as
    /// `osp_client::Player::right` and `osp_render::Camera::right`. Returns
    /// `None` when the head is looking straight along `up`, where "right" is
    /// undefined.
    pub fn right(&self) -> Option<Vector3> {
        right_axis(self.forward, self.up)
    }
}

/// The result of spatializing one sound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialParams {
    /// Linear amplitude in `0.0..=1.0`.
    pub gain: f32,
    /// Stereo position in `-1.0` (hard left) `..=1.0` (hard right).
    pub pan: f32,
    /// Straight-line distance from listener to source in world units.
    pub distance: f32,
}

impl SpatialParams {
    /// An inaudible result, used for invalid inputs and out-of-range sources.
    pub const SILENT: Self = Self {
        gain: 0.0,
        pan: 0.0,
        distance: f32::INFINITY,
    };
}

/// Spatializes a source at `source_position` for `listener`.
///
/// * `max_distance` is the audible radius. Sources at or beyond it are
///   silent; a smooth fade over the outer 20% avoids a hard cutoff. A
///   non-finite or non-positive value makes every source silent.
/// * `rolloff` scales inverse-distance attenuation: `0.0` is no falloff,
///   `1.0` halves the gain at roughly two reference distances. Negative and
///   non-finite values are treated as `0.0`.
///
/// Coincident source and listener produce full gain and centered pan.
/// Non-finite positions yield [`SpatialParams::SILENT`], and a degenerate
/// listening direction still yields a finite gain with centered pan.
pub fn spatialize(
    listener: &Listener,
    source_position: Vector3,
    max_distance: f32,
    rolloff: f32,
) -> SpatialParams {
    if !finite(listener.position) || !finite(source_position) {
        return SpatialParams::SILENT;
    }

    let offset = source_position - listener.position;
    let distance = offset.length();
    if !distance.is_finite() {
        return SpatialParams::SILENT;
    }

    if !max_distance.is_finite() || max_distance <= 0.0 {
        return SpatialParams {
            distance,
            ..SpatialParams::SILENT
        };
    }
    if distance >= max_distance {
        return SpatialParams {
            distance,
            ..SpatialParams::SILENT
        };
    }

    let rolloff = if rolloff.is_finite() {
        rolloff.max(0.0)
    } else {
        0.0
    };

    let gain = attenuation(distance, max_distance, rolloff);
    let pan = if distance <= PAN_EPSILON {
        0.0
    } else {
        match right_axis(listener.forward, listener.up) {
            Some(right) => (Vector3::dot(offset, right) / distance).clamp(-1.0, 1.0),
            None => 0.0,
        }
    };

    SpatialParams {
        gain: gain.clamp(0.0, 1.0),
        pan,
        distance,
    }
}

/// Inverse-distance falloff with a unity-radius near the listener, times a
/// smooth fade to silence over the last part of the audible range.
fn attenuation(distance: f32, max_distance: f32, rolloff: f32) -> f32 {
    let inverse = if distance <= REFERENCE_DISTANCE {
        1.0
    } else {
        let d = distance / REFERENCE_DISTANCE;
        (1.0 / (1.0 + rolloff * (d - 1.0))).min(1.0)
    };

    let fade_start = max_distance * FADE_START;
    let fade = if distance <= fade_start {
        1.0
    } else {
        let t = ((max_distance - distance) / (max_distance - fade_start)).clamp(0.0, 1.0);
        // Smoothstep: continuous value and slope at both ends of the band.
        t * t * (3.0 - 2.0 * t)
    };

    inverse * fade
}

/// True when every component is a real number (no NaN or infinity).
fn finite(v: Vector3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// `forward × up`, normalized, or `None` for degenerate/non-finite input.
fn right_axis(forward: Vector3, up: Vector3) -> Option<Vector3> {
    if !finite(forward) || !finite(up) {
        return None;
    }
    let right = Vector3::cross(forward, up);
    let length = right.length();
    if !length.is_finite() || length <= PAN_EPSILON {
        return None;
    }
    Some(right / length)
}

#[cfg(test)]
mod tests {
    use super::*;

    const Z_UP: Vector3 = Vector3::make(0.0, 0.0, 1.0);

    fn listener() -> Listener {
        // Standing at the origin, looking down +X.
        Listener::new(Vector3::zero(), Vector3::make(1.0, 0.0, 0.0), Z_UP)
    }

    fn stereo_energy(params: SpatialParams) -> f32 {
        // The same equal-power law the mixer applies.
        let angle = (params.pan + 1.0) * std::f32::consts::FRAC_PI_4;
        let left = angle.cos() * params.gain;
        let right = angle.sin() * params.gain;
        left * left + right * right
    }

    #[test]
    fn source_in_front_is_centered() {
        let params = spatialize(&listener(), Vector3::make(10.0, 0.0, 0.0), 100.0, 1.0);
        assert!(params.gain > 0.0);
        assert!(params.pan.abs() < 1e-4, "pan was {}", params.pan);
        assert!((params.distance - 10.0).abs() < 1e-4);
    }

    #[test]
    fn source_behind_is_centered() {
        let params = spatialize(&listener(), Vector3::make(-10.0, 0.0, 0.0), 100.0, 1.0);
        assert!(params.gain > 0.0);
        assert!(params.pan.abs() < 1e-4, "pan was {}", params.pan);
    }

    #[test]
    fn left_and_right_pan_to_opposite_sides() {
        // Facing +X with Z up, screen-left is +Y and screen-right is -Y.
        let left = spatialize(&listener(), Vector3::make(0.0, 10.0, 0.0), 100.0, 1.0);
        let right = spatialize(&listener(), Vector3::make(0.0, -10.0, 0.0), 100.0, 1.0);
        assert!((left.pan + 1.0).abs() < 1e-4, "left pan was {}", left.pan);
        assert!(
            (right.pan - 1.0).abs() < 1e-4,
            "right pan was {}",
            right.pan
        );
    }

    #[test]
    fn gain_falls_with_distance() {
        let listener = listener();
        let near = spatialize(&listener, Vector3::make(2.0, 0.0, 0.0), 100.0, 1.0);
        let far = spatialize(&listener, Vector3::make(20.0, 0.0, 0.0), 100.0, 1.0);
        assert!(near.gain > far.gain);
        assert!(far.gain > 0.0);
    }

    #[test]
    fn rolloff_zero_keeps_gain_until_the_edge_fade() {
        let params = spatialize(&listener(), Vector3::make(30.0, 0.0, 0.0), 100.0, 0.0);
        assert!((params.gain - 1.0).abs() < 1e-5, "gain was {}", params.gain);
    }

    #[test]
    fn sources_beyond_max_distance_are_silent() {
        let listener = listener();
        let at_edge = spatialize(&listener, Vector3::make(100.0, 0.0, 0.0), 100.0, 1.0);
        let beyond = spatialize(&listener, Vector3::make(150.0, 0.0, 0.0), 100.0, 1.0);
        assert_eq!(at_edge.gain, 0.0);
        assert_eq!(beyond.gain, 0.0);
        assert_eq!(beyond.pan, 0.0);
    }

    #[test]
    fn fades_smoothly_towards_max_distance() {
        let listener = listener();
        let inside = spatialize(&listener, Vector3::make(79.0, 0.0, 0.0), 100.0, 0.0);
        let edge = spatialize(&listener, Vector3::make(99.0, 0.0, 0.0), 100.0, 0.0);
        assert!(inside.gain > edge.gain);
        assert!(edge.gain > 0.0);
    }

    #[test]
    fn equal_power_across_the_field() {
        let listener = listener_rotated();
        for side in [-10.0f32, -4.0, 0.0, 3.0, 10.0] {
            let params = spatialize(&listener, Vector3::make(6.0, side, 0.0), 100.0, 0.5);
            let energy = stereo_energy(params);
            assert!(
                (energy - params.gain * params.gain).abs() < 1e-5,
                "energy {energy} != gain² {}",
                params.gain * params.gain
            );
        }
    }

    #[test]
    fn left_and_right_are_symmetric() {
        let listener = listener();
        let left = spatialize(&listener, Vector3::make(5.0, -8.0, 1.0), 100.0, 0.4);
        let right = spatialize(&listener, Vector3::make(5.0, 8.0, 1.0), 100.0, 0.4);
        assert!((left.gain - right.gain).abs() < 1e-5);
        assert!((left.pan + right.pan).abs() < 1e-5);
        assert!((left.distance - right.distance).abs() < 1e-5);
    }

    #[test]
    fn coincident_source_is_full_and_centered() {
        let listener = listener();
        let params = spatialize(&listener, listener.position, 100.0, 1.0);
        assert_eq!(params.gain, 1.0);
        assert_eq!(params.pan, 0.0);
        assert_eq!(params.distance, 0.0);
    }

    #[test]
    fn looks_straight_up_disable_pan_but_keep_gain() {
        let listener = Listener::new(Vector3::zero(), Z_UP, Z_UP);
        let params = spatialize(&listener, Vector3::make(0.0, 5.0, 0.0), 100.0, 1.0);
        assert!(params.gain > 0.0);
        assert_eq!(params.pan, 0.0);
    }

    #[test]
    fn non_finite_inputs_are_silent_not_nan() {
        let listener = listener();
        let bad_source = Vector3::make(f32::NAN, 0.0, 0.0);
        let params = spatialize(&listener, bad_source, 100.0, 1.0);
        assert_eq!(params.gain, 0.0);
        assert_eq!(params.pan, 0.0);
        assert!(params.distance.is_infinite());

        let bad_listener = Listener::new(
            Vector3::make(f32::INFINITY, 0.0, 0.0),
            Vector3::make(1.0, 0.0, 0.0),
            Z_UP,
        );
        assert_eq!(
            spatialize(&bad_listener, Vector3::zero(), 100.0, 1.0),
            SpatialParams::SILENT
        );

        let params = spatialize(&listener, Vector3::make(5.0, 0.0, 0.0), f32::NAN, 1.0);
        assert_eq!(params.gain, 0.0);
        let params = spatialize(&listener, Vector3::make(5.0, 0.0, 0.0), 100.0, f32::NAN);
        assert!(params.gain.is_finite());
    }

    fn listener_rotated() -> Listener {
        // Facing +Y so the pan test also covers a non-trivial right axis.
        Listener::new(Vector3::zero(), Vector3::make(0.0, 1.0, 0.0), Z_UP)
    }
}

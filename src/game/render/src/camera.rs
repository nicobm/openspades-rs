//! Free-fly camera for the render bring-up.
//!
//! OpenSpades uses Z-up coordinates. The camera is defined by a position, a
//! yaw (around Z) and a pitch, and produces a WebGPU/NDC-Z projection matrix
//! (depth range `0..1`).

use osp_core::math::{Matrix4, Vector3};

#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub position: Vector3,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_y: f32,
    pub z_near: f32,
    pub z_far: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            position: Vector3::make(256.0, 256.0, 40.0),
            yaw: 0.0,
            pitch: -0.35,
            fov_y: 1.15,
            z_near: 0.1,
            z_far: 2000.0,
        }
    }
}

impl Camera {
    pub fn forward(&self) -> Vector3 {
        let cp = self.pitch.cos();
        Vector3::make(
            cp * self.yaw.cos(),
            cp * self.yaw.sin(),
            self.pitch.sin(),
        )
    }

    pub fn right(&self) -> Vector3 {
        Vector3::make(self.yaw.sin(), -self.yaw.cos(), 0.0)
    }

    pub fn up(&self) -> Vector3 {
        Vector3::cross(self.right(), self.forward())
    }

    pub fn view_matrix(&self) -> Matrix4 {
        let f = self.forward().normalize();
        let s = self.right().normalize();
        let u = Vector3::cross(s, f).normalize();
        let eye = self.position;
        Matrix4::new(
            s.x,
            u.x,
            -f.x,
            0.0,
            s.y,
            u.y,
            -f.y,
            0.0,
            s.z,
            u.z,
            -f.z,
            0.0,
            -Vector3::dot(s, eye),
            -Vector3::dot(u, eye),
            Vector3::dot(f, eye),
            1.0,
        )
    }

    /// WebGPU clip-space projection: X/Y in `[-1, 1]`, Z in `[0, 1]`.
    pub fn projection_matrix(&self, aspect: f32) -> Matrix4 {
        let f = 1.0 / (self.fov_y * 0.5).tan();
        let nf = 1.0 / (self.z_near - self.z_far);
        Matrix4::new(
            f / aspect,
            0.0,
            0.0,
            0.0,
            0.0,
            f,
            0.0,
            0.0,
            0.0,
            0.0,
            self.z_far * nf,
            -1.0,
            0.0,
            0.0,
            self.z_near * self.z_far * nf,
            0.0,
        )
    }

    pub fn view_projection(&self, aspect: f32) -> Matrix4 {
        self.projection_matrix(aspect) * self.view_matrix()
    }

    /// Moves in camera-local space (X right, Y forward, Z up).
    pub fn move_local(&mut self, right: f32, forward: f32, up: f32) {
        self.position += self.right() * right;
        self.position += self.forward() * forward;
        self.position.z += up;
    }

    pub fn look(&mut self, delta_yaw: f32, delta_pitch: f32) {
        self.yaw += delta_yaw;
        self.pitch = (self.pitch + delta_pitch).clamp(-1.5, 1.5);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forward_and_up_are_orthonormal() {
        let camera = Camera {
            yaw: 0.7,
            pitch: 0.3,
            ..Default::default()
        };
        let f = camera.forward().normalize();
        let r = camera.right().normalize();
        let u = camera.up().normalize();
        assert!((Vector3::dot(f, r)).abs() < 1e-5);
        assert!((Vector3::dot(f, u)).abs() < 1e-5);
        assert!((Vector3::dot(r, u)).abs() < 1e-5);
    }

    #[test]
    fn right_is_forward_cross_up() {
        let up = Vector3::make(0.0, 0.0, 1.0);
        for yaw in [0.0, 0.7, 2.0, -1.3] {
            let camera = Camera {
                yaw,
                pitch: 0.0,
                ..Default::default()
            };
            let expected = Vector3::cross(camera.forward(), up).normalize();
            let right = camera.right().normalize();
            let dx = right.x - expected.x;
            let dy = right.y - expected.y;
            let dz = right.z - expected.z;
            assert!((dx * dx + dy * dy + dz * dz).sqrt() < 1e-5, "yaw {yaw}");
        }
    }

    #[test]
    fn view_moves_eye_to_origin() {
        let camera = Camera::default();
        let view = camera.view_matrix();
        let p = (view * camera.position).xyz();
        assert!(p.x.abs() < 1e-4 && p.y.abs() < 1e-4 && p.z.abs() < 1e-4);
    }

    #[test]
    fn projection_maps_near_to_zero_and_far_to_one() {
        let camera = Camera::default();
        let p = camera.projection_matrix(16.0 / 9.0);
        let near = p * Vector3::make(0.0, 0.0, -camera.z_near);
        let far = p * Vector3::make(0.0, 0.0, -camera.z_far);
        assert!((near.z / near.w - 0.0).abs() < 1e-4);
        assert!((far.z / far.w - 1.0).abs() < 1e-4);
    }
}

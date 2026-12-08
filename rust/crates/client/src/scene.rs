//! Port of `Sources/Client/SceneDefinition.*`.

use osp_core::math::{Matrix4, Vector3, Vector4};

#[derive(Debug, Clone)]
pub struct SceneDefinition {
    pub viewport_left: i32,
    pub viewport_top: i32,
    pub viewport_width: i32,
    pub viewport_height: i32,
    pub fov_x: f32,
    pub fov_y: f32,
    pub view_origin: Vector3,
    pub view_axis: [Vector3; 3],
    pub z_near: f32,
    pub z_far: f32,
    pub skip_world: bool,

    pub depth_of_field_focal_length: f32,
    pub depth_of_field_near_blur_strength: f32,
    pub depth_of_field_far_blur_strength: f32,

    pub time: u32,
    pub deny_camera_blur: bool,

    pub blur_vignette: f32,
    pub global_blur: f32,
    pub saturation: f32,
    pub radial_blur: f32,
}

impl Default for SceneDefinition {
    fn default() -> Self {
        Self {
            viewport_left: 0,
            viewport_top: 0,
            viewport_width: 0,
            viewport_height: 0,
            fov_x: 0.0,
            fov_y: 0.0,
            view_origin: Vector3::zero(),
            view_axis: [Vector3::zero(); 3],
            z_near: 0.0,
            z_far: 0.0,
            skip_world: false,
            depth_of_field_focal_length: 0.0,
            depth_of_field_near_blur_strength: 1.0,
            depth_of_field_far_blur_strength: 0.0,
            time: 0,
            deny_camera_blur: true,
            blur_vignette: 0.0,
            global_blur: 0.0,
            saturation: 1.0,
            radial_blur: 0.0,
        }
    }
}

impl SceneDefinition {
    pub fn to_opengl_projection_matrix(&self) -> Matrix4 {
        let near = self.z_near;
        let far = self.z_far;
        let t = near * (self.fov_y * 0.5).tan();
        let r = near * (self.fov_x * 0.5).tan();
        let a = r * 2.0;
        let b = t * 2.0;
        let c = far - near;

        let mut mat = Matrix4::default();
        mat.m[0] = near * 2.0 / a;
        mat.m[1] = 0.0;
        mat.m[2] = 0.0;
        mat.m[3] = 0.0;
        mat.m[4] = 0.0;
        mat.m[5] = near * 2.0 / b;
        mat.m[6] = 0.0;
        mat.m[7] = 0.0;
        mat.m[8] = 0.0;
        mat.m[9] = 0.0;
        mat.m[10] = -(far + near) / c;
        mat.m[11] = -1.0;
        mat.m[12] = 0.0;
        mat.m[13] = 0.0;
        mat.m[14] = -(far * near * 2.0) / c;
        mat.m[15] = 0.0;
        mat
    }

    pub fn to_view_matrix(&self) -> Matrix4 {
        let mut mat = Matrix4::identity();
        mat.m[0] = self.view_axis[0].x;
        mat.m[4] = self.view_axis[0].y;
        mat.m[8] = self.view_axis[0].z;
        mat.m[1] = self.view_axis[1].x;
        mat.m[5] = self.view_axis[1].y;
        mat.m[9] = self.view_axis[1].z;
        mat.m[2] = -self.view_axis[2].x;
        mat.m[6] = -self.view_axis[2].y;
        mat.m[10] = -self.view_axis[2].z;

        let v: Vector4 = mat * self.view_origin;
        mat.m[12] = -v.x;
        mat.m[13] = -v.y;
        mat.m[14] = -v.z;
        mat
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_matrix_moves_origin_to_zero() {
        let mut scene = SceneDefinition::default();
        scene.view_origin = Vector3::make(3.0, 4.0, 5.0);
        scene.view_axis = [
            Vector3::make(1.0, 0.0, 0.0),
            Vector3::make(0.0, 1.0, 0.0),
            Vector3::make(0.0, 0.0, 1.0),
        ];
        let view = scene.to_view_matrix();
        let p = (view * scene.view_origin).xyz();
        assert!(p.x.abs() < 1e-6 && p.y.abs() < 1e-6 && p.z.abs() < 1e-6);
    }

    #[test]
    fn projection_has_opengl_layout() {
        let mut scene = SceneDefinition::default();
        scene.z_near = 0.1;
        scene.z_far = 100.0;
        scene.fov_x = 1.0;
        scene.fov_y = 1.0;
        let p = scene.to_opengl_projection_matrix();
        assert_eq!(p.m[11], -1.0);
        assert_eq!(p.m[15], 0.0);
        assert!(p.m[0] > 0.0 && p.m[5] > 0.0 && p.m[10] < 0.0);
    }
}

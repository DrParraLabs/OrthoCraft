use std::f64::consts::FRAC_PI_2;

use glam::{DMat4, DVec3, DVec4, Mat4};
use orthocraft_core::{Aabb, Ray};

/// Standard clinical camera presets for orthodontic inspection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraPreset {
    Perspective,
    UpperOcclusal,
    LowerOcclusal,
    Frontal,
    RightLateral,
    LeftLateral,
}

impl CameraPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Perspective => "3D",
            Self::UpperOcclusal => "Superior",
            Self::LowerOcclusal => "Inferior",
            Self::Frontal => "Frontal",
            Self::RightLateral => "Lat. Der.",
            Self::LeftLateral => "Lat. Izq.",
        }
    }
}

/// Vertical world up-axis convention used by the loaded STL scanner.
/// - `YUp`: Medit, iTero, OpenGL standard (+Y superior, +Z anterior).
/// - `ZUp`: 3Shape, CAD/CBCT standard (+Z superior, -Y anterior).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpAxis {
    YUp,
    ZUp,
}

impl UpAxis {
    pub fn label(self) -> &'static str {
        match self {
            Self::YUp => "Y-Up",
            Self::ZUp => "Z-Up",
        }
    }

    pub fn vec(self) -> DVec3 {
        match self {
            Self::YUp => DVec3::Y,
            Self::ZUp => DVec3::Z,
        }
    }
}

/// Orbit/pan/zoom camera in double precision.
#[derive(Debug, Clone)]
pub struct OrbitCamera {
    pub target: DVec3,
    pub distance: f64,
    pub up_axis: UpAxis,
    /// Azimuth around the vertical up axis (radians). 0 looks at the frontal incisors.
    pub yaw: f64,
    /// Elevation from horizontal plane (radians). +PI/2 looks from superior down.
    pub pitch: f64,
    pub fov_y_rad: f64,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            target: DVec3::ZERO,
            distance: 110.0,
            up_axis: UpAxis::ZUp,
            yaw: 0.35,
            pitch: 0.45,
            fov_y_rad: 40.0_f64.to_radians(),
        }
    }
}

impl OrbitCamera {
    pub fn set_preset(&mut self, preset: CameraPreset) {
        match preset {
            CameraPreset::Perspective => {
                self.yaw = 0.42;
                self.pitch = 0.48;
            }
            CameraPreset::UpperOcclusal => {
                self.yaw = 0.0;
                self.pitch = FRAC_PI_2 - 0.01;
            }
            CameraPreset::LowerOcclusal => {
                self.yaw = 0.0;
                self.pitch = -(FRAC_PI_2 - 0.01);
            }
            CameraPreset::Frontal => {
                self.yaw = 0.0;
                self.pitch = 0.05;
            }
            CameraPreset::RightLateral => {
                self.yaw = -FRAC_PI_2;
                self.pitch = 0.05;
            }
            CameraPreset::LeftLateral => {
                self.yaw = FRAC_PI_2;
                self.pitch = 0.05;
            }
        }
    }

    pub fn fit_bounds(&mut self, aabb: Aabb) {
        if !aabb.is_valid() {
            return;
        }
        self.target = aabb.center();
        let radius = aabb.radius().max(10.0);
        self.distance = (radius / (self.fov_y_rad * 0.5).sin()) * 1.15;
    }

    pub fn orbit(&mut self, delta_yaw: f64, delta_pitch: f64) {
        self.yaw += delta_yaw;
        let max_pitch = FRAC_PI_2 - 0.01;
        self.pitch = (self.pitch + delta_pitch).clamp(-max_pitch, max_pitch);
    }

    pub fn pan(&mut self, delta_right: f64, delta_up: f64) {
        let forward = (self.target - self.eye()).normalize();
        let world_up = self.up_axis.vec();
        let right = forward.cross(world_up).normalize_or_zero();
        let up = right.cross(forward).normalize_or_zero();
        let scale = self.distance * 0.0014;
        self.target += (-right * delta_right + up * delta_up) * scale;
    }

    pub fn zoom(&mut self, factor: f64) {
        self.distance = (self.distance * factor).clamp(8.0, 600.0);
    }

    pub fn eye(&self) -> DVec3 {
        let cos_p = self.pitch.cos();
        let dir = match self.up_axis {
            UpAxis::ZUp => DVec3::new(
                self.yaw.sin() * cos_p,
                -self.yaw.cos() * cos_p,
                self.pitch.sin(),
            ),
            UpAxis::YUp => DVec3::new(
                self.yaw.sin() * cos_p,
                self.pitch.sin(),
                self.yaw.cos() * cos_p,
            ),
        };
        self.target + dir * self.distance
    }

    pub fn view_matrix_d(&self) -> DMat4 {
        let eye = self.eye();
        let f = (self.target - eye).normalize();
        let s = f.cross(self.up_axis.vec()).normalize();
        let u = s.cross(f);
        DMat4::from_cols(
            DVec4::new(s.x, u.x, -f.x, 0.0),
            DVec4::new(s.y, u.y, -f.y, 0.0),
            DVec4::new(s.z, u.z, -f.z, 0.0),
            DVec4::new(-s.dot(eye), -u.dot(eye), f.dot(eye), 1.0),
        )
    }

    pub fn proj_matrix_d(&self, aspect: f64) -> DMat4 {
        let near = (self.distance * 0.02).max(0.2);
        let far = (self.distance * 20.0).max(500.0);
        let f = 1.0 / (self.fov_y_rad * 0.5).tan();
        let inv_nf = 1.0 / (near - far);
        DMat4::from_cols(
            DVec4::new(f / aspect.max(0.1), 0.0, 0.0, 0.0),
            DVec4::new(0.0, f, 0.0, 0.0),
            DVec4::new(0.0, 0.0, far * inv_nf, -1.0),
            DVec4::new(0.0, 0.0, near * far * inv_nf, 0.0),
        )
    }

    pub fn view_proj_f32(&self, aspect: f32) -> Mat4 {
        (self.proj_matrix_d(aspect as f64) * self.view_matrix_d()).as_mat4()
    }

    /// Generates a world-space ray from normalized device coordinates `[-1, 1]`.
    pub fn ndc_to_ray(&self, ndc_x: f64, ndc_y: f64, aspect: f64) -> Ray {
        let inv_vp = (self.proj_matrix_d(aspect) * self.view_matrix_d()).inverse();
        let near_ndc = DVec4::new(ndc_x, ndc_y, 0.0, 1.0);
        let far_ndc = DVec4::new(ndc_x, ndc_y, 1.0, 1.0);

        let near_w = inv_vp * near_ndc;
        let far_w = inv_vp * far_ndc;
        let near_pt = near_w.truncate() / near_w.w;
        let far_pt = far_w.truncate() / far_w.w;

        Ray::new(near_pt, far_pt - near_pt)
    }

    /// Projects a 3D world point (mm) into `[0..width, 0..height]` viewport-local coordinates.
    pub fn project_to_viewport(
        &self,
        world_pt: DVec3,
        viewport_width: f32,
        viewport_height: f32,
    ) -> Option<[f32; 2]> {
        let aspect = (viewport_width / viewport_height.max(1.0)) as f64;
        let vp = self.proj_matrix_d(aspect) * self.view_matrix_d();
        let clip = vp * DVec4::new(world_pt.x, world_pt.y, world_pt.z, 1.0);
        if clip.w <= 1e-5 {
            return None;
        }
        let ndc = clip.truncate() / clip.w;
        if ndc.z < 0.0 || ndc.z > 1.0 {
            return None;
        }
        let x = ((ndc.x + 1.0) * 0.5) as f32 * viewport_width;
        let y = ((1.0 - ndc.y) * 0.5) as f32 * viewport_height;
        Some([x, y])
    }
}

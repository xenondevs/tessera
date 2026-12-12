use super::quad::Affine;
use crate::resource::model::DisplayContext;
use ultraviolet::{Mat3, Vec3};

const BLOCK_CENTER: Vec3 = Vec3 { x: 0.5, y: 0.5, z: 0.5 };

#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub enum Camera {
    /// Model's `display.gui` transform (falls back to `Transform::BLOCK_GUI` for blocks/models
    /// and `Transform::IDENTITY` for items)
    #[default]
    Gui,
    /// Model's transform for a display context.
    Display(DisplayContext),
    /// Custom ortho camera angle and target.
    Custom {
        /// Rotation around the vertical (Y) axis in degrees.
        yaw: f32,
        /// Elevation/tilt around the horizontal (X) axis in degrees (positive looks down from above).
        pitch: f32,
        /// Roll around the viewing (Z) axis in degrees.
        roll: f32,
        /// Uniform zoom factor (1.0 = 1 block spans the shorter viewport dimension).
        zoom: f32,
        /// World-space point centered in the viewport (defaults to `(0.5, 0.5, 0.5)`).
        target: Vec3,
    },
}

impl Camera {
    /// Default Minecraft block GUI isometric view
    pub const ISOMETRIC: Self = Self::Custom {
        yaw: 225.0,
        pitch: 30.0,
        roll: 0.0,
        zoom: 0.625,
        target: BLOCK_CENTER,
    };

    pub const fn custom(yaw: f32, pitch: f32, roll: f32, zoom: f32) -> Self {
        Self::Custom { yaw, pitch, roll, zoom, target: BLOCK_CENTER }
    }

    pub fn with_target(self, target: impl Into<Vec3>) -> Self {
        match self {
            Self::Custom { yaw, pitch, roll, zoom, .. } => Self::Custom { yaw, pitch, roll, zoom, target: target.into() },
            other => other,
        }
    }

    /// Builds a camera at `from` looking at `target`.
    pub fn look_at(from: Vec3, target: Vec3, up: Vec3, zoom: f32) -> Self {
        let delta = from - target;
        let back = if delta.mag_sq() > 1e-12 {
            delta.normalized()
        } else {
            Vec3::unit_z()
        };

        let mut right = up.cross(back);
        if right.mag_sq() <= 1e-12 {
            let fallback = if back.y.abs() > 0.9 { Vec3::unit_z() } else { Vec3::unit_y() };
            right = fallback.cross(back);
        }
        let right = right.normalized();
        let cam_up = back.cross(right);

        let pitch = back.y.clamp(-1.0, 1.0).asin().to_degrees();
        let (yaw, roll) = if back.y.abs() < 0.999_999 {
            ((-back.x).atan2(back.z).to_degrees(), (-right.y).atan2(cam_up.y).to_degrees())
        } else {
            (0.0, cam_up.x.atan2(right.x).to_degrees())
        };

        Self::Custom { yaw, pitch, roll, zoom, target }
    }

    pub(crate) fn custom_view(yaw: f32, pitch: f32, roll: f32, zoom: f32, target: Vec3) -> Affine {
        let rot = Mat3::from_rotation_z(roll.to_radians())
            * Mat3::from_rotation_x(pitch.to_radians())
            * Mat3::from_rotation_y(yaw.to_radians());
        let linear = rot * Mat3::from_nonuniform_scale(Vec3::broadcast(zoom));
        Affine { linear, translation: -(linear * target) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resource::model::Transform;

    fn assert_vec_eq(a: Vec3, b: Vec3, eps: f32) {
        assert!((a - b).mag() < eps, "vectors differ: {a:?} vs {b:?} (diff {})", (a - b).mag());
    }

    #[test]
    fn isometric_matches_block_gui() {
        let gui = Affine::gui(&Transform::BLOCK_GUI);
        let Camera::Custom { yaw, pitch, roll, zoom, target } = Camera::ISOMETRIC else {
            unreachable!();
        };
        let iso = Camera::custom_view(yaw, pitch, roll, zoom, target);
        for p in [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.5, 0.5, 0.5),
            Vec3::new(1.0, 1.0, 1.0),
        ] {
            assert_vec_eq(gui.apply(p), iso.apply(p), 1e-5);
        }
    }

    #[test]
    fn look_at_round_trips_view_axes() {
        let target = Vec3::new(2.0, 3.0, -1.0);
        let from = target + Vec3::new(3.0, 4.0, -5.0);
        let zoom = 0.5;
        let Camera::Custom { yaw, pitch, roll, zoom: z, target: t } = Camera::look_at(from, target, Vec3::unit_y(), zoom) else {
            unreachable!();
        };
        let view = Camera::custom_view(yaw, pitch, roll, z, t);

        // Target maps to view origin
        assert_vec_eq(view.apply(target), Vec3::zero(), 1e-5);
        // Camera pos maps to +z in view space
        let cam_view = view.apply(from);
        assert!(cam_view.x.abs() < 1e-4 && cam_view.y.abs() < 1e-4 && cam_view.z > 0.0);
    }

    #[test]
    fn look_at_handles_top_down() {
        let target = Vec3::new(0.5, 0.5, 0.5);
        let from = Vec3::new(0.5, 5.5, 0.5);
        let Camera::Custom { yaw, pitch, roll, zoom, target: t } = Camera::look_at(from, target, Vec3::unit_y(), 1.0) else {
            unreachable!();
        };
        assert!((pitch - 90.0).abs() < 1e-4);
        let view = Camera::custom_view(yaw, pitch, roll, zoom, t);
        assert_vec_eq(view.apply(target), Vec3::zero(), 1e-5);
        let cam_view = view.apply(from);
        assert!(cam_view.x.abs() < 1e-4 && cam_view.y.abs() < 1e-4 && cam_view.z > 0.0);
    }

    #[test]
    fn look_at_matches_an_independent_orthonormal_frame() {
        let center = Vec3::new(0.5, -1.25, 2.);
        let up = Vec3::new(1., 3., -2.);
        for x in -2..=2 {
            for y in -2..=2 {
                for z in -2..=2 {
                    let offset = Vec3::new(x as f32, y as f32, z as f32);
                    if offset == Vec3::zero() {
                        continue;
                    }
                    let back = offset.normalized();
                    let right = up.cross(back).normalized();
                    let vertical = back.cross(right);
                    let Camera::Custom { yaw, pitch, roll, zoom, target } = Camera::look_at(center + offset, center, up, 1.75)
                    else {
                        unreachable!()
                    };
                    let view = Camera::custom_view(yaw, pitch, roll, zoom, target);
                    for (axis, expected) in [(right, Vec3::unit_x()), (vertical, Vec3::unit_y()), (back, Vec3::unit_z())] {
                        assert_vec_eq(view.apply(center + axis), expected * 1.75, 1e-5);
                    }
                }
            }
        }
    }

    #[test]
    fn coincident_camera_and_target_have_a_finite_fallback() {
        let center = Vec3::new(2., 5., -1.);
        let Camera::Custom { yaw, pitch, roll, zoom, target } = Camera::look_at(center, center, Vec3::zero(), 1.) else {
            unreachable!()
        };
        let view = Camera::custom_view(yaw, pitch, roll, zoom, target);
        assert_vec_eq(view.apply(center), Vec3::zero(), 1e-6);
        assert_vec_eq(view.apply(center + Vec3::unit_z()), Vec3::unit_z(), 1e-6);
    }
}

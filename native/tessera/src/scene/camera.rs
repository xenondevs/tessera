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

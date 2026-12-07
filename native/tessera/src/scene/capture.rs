use super::end_portal::EndPortal;
use super::quad;
use super::quad::{Affine, ScreenQuad, Surface, edge_det, normal_matrix, to_screen};
use super::rasterize::{AlphaCutout, PassKind, QuadKind, Shader, Side};
use super::shade::shade_for;
use crate::capture::lookup::Capture;
use crate::direction::{Direction, Quadrant};
use crate::resource::ResourceId;
use crate::resource::cache::Caches;
use crate::resource::texture::sprite::{Sprite, missing_sprite};
use std::str::FromStr;
use std::sync::Arc;
use tessera_capture::model;
use tessera_capture::model::{Draw, DrawGeometry, Effect, Pose, QuadKind as CapQuadKind};
use ultraviolet::{Mat3, Vec3};

/// A face's corners c0 < c1 < c2 in ascending index order
const FACE_CORNERS: [[usize; 3]; 6] = {
    let mut out = [[0; 3]; 6];
    let mut d = 0;
    while d < 6 {
        let [a, b, c, e] = quad::FACE_CORNERS[d];
        let mut mask = 1u8 << a | 1 << b | 1 << c | 1 << e;
        let mut i = 0;
        while i < 3 {
            out[d][i] = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            i += 1;
        }
        d += 1;
    }
    out
};

const OUTWARD: [f32; 6] = [-1.0, 1.0, 1.0, -1.0, -1.0, 1.0];

impl From<model::Direction> for Direction {
    fn from(direction: model::Direction) -> Self {
        match direction {
            model::Direction::Down => Direction::Down,
            model::Direction::Up => Direction::Up,
            model::Direction::North => Direction::North,
            model::Direction::South => Direction::South,
            model::Direction::West => Direction::West,
            model::Direction::East => Direction::East,
        }
    }
}

pub struct CapturedMaterial {
    sprite: Arc<Sprite>,
    pass: PassKind,
    cull: bool,
    tint: u32,
    light_emission: u8,
    shade: Option<Direction>,
}

async fn sprite(caches: &Caches, texture: &str, subject: &ResourceId) -> Arc<Sprite> {
    let diag = caches.diagnostics();
    let Ok(id) = ResourceId::from_str(texture) else {
        diag.error(subject, || format!("Capture texture {texture} has an invalid id"));
        return missing_sprite().clone();
    };
    match caches
        .textures
        .sprite(&caches.resources, &id, Quadrant::R0, (0.0, 0.0), (1.0, 1.0))
        .await
    {
        Ok(sprite) => sprite,
        Err(err) => {
            diag.error(subject, || {
                format!("Failed to resolve sprite for captured texture {texture}: {err}")
            });
            missing_sprite().clone()
        }
    }
}

pub async fn shaders(caches: &Caches, capture: Capture<'_>, subject: &ResourceId) -> Vec<Shader> {
    let mut out = Vec::with_capacity(capture.draws.len());
    for draw in capture.draws {
        out.push(match draw.geometry {
            DrawGeometry::Effect { effect: Effect::EndPortal { layers, sky, portal }, .. } => {
                let sky = sprite(caches, sky, subject).await;
                let portal = sprite(caches, portal, subject).await;
                Shader::EndPortal(Arc::new(EndPortal::new(sky, portal, *layers, 0.0)))
            }
            _ => Shader::Sprite,
        })
    }
    out
}

pub async fn materials(caches: &Caches, capture: Capture<'_>, tints: &[u32], subject: &ResourceId) -> Vec<CapturedMaterial> {
    fn cutout(value: f32, subject: &ResourceId, caches: &Caches) -> AlphaCutout {
        if value == 0.1 {
            return AlphaCutout::Tenth;
        }
        if value == 0.5 {
            return AlphaCutout::Half;
        }
        caches
            .diagnostics()
            .warn(subject, || format!("Unknown alpha cutout {value}."));
        if value < 0.3 { AlphaCutout::Tenth } else { AlphaCutout::Half }
    }

    let mut out = Vec::with_capacity(capture.materials.len());
    for mat in capture.materials {
        let sprite = sprite(caches, mat.texture, subject).await;

        let pass = if mat.blend {
            PassKind::Translucent
        } else if let Some(value) = mat.alpha_cutout {
            PassKind::Cutout(cutout(value, subject, caches))
        } else {
            PassKind::Opaque
        };
        let tint = mat.tint_color.unwrap_or_else(|| {
            mat.tint_index
                .and_then(|idx| tints.get(usize::from(idx)).copied())
                .unwrap_or(u32::MAX)
        });

        out.push(CapturedMaterial {
            sprite,
            pass,
            cull: mat.cull,
            tint,
            light_emission: mat.light_emission,
            shade: mat.shade.map(Direction::from),
        })
    }

    out
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn project(
    cap: Capture<'_>,
    materials: &[CapturedMaterial],
    shaders: &[Shader],
    view: &Affine,
    lights: &[Vec3; 2],
    shades: &[f32; 6],
    width: u32,
    height: u32,
    out: &mut Vec<ScreenQuad>,
) -> usize {
    fn to_affine(pose: &Pose) -> Affine {
        let mat = &pose.0;
        Affine {
            // TODO generate to col major in generator
            linear: Mat3::new(
                Vec3::new(mat[0], mat[4], mat[8]),
                Vec3::new(mat[1], mat[5], mat[9]),
                Vec3::new(mat[2], mat[6], mat[10]),
            ),
            translation: Vec3::new(mat[3], mat[7], mat[11]),
        }
    }

    fn to_surface(mat: &CapturedMaterial, shade: f32, kind: QuadKind, side: Side) -> Surface {
        Surface {
            sprite: mat.sprite.clone(),
            shader: Shader::Sprite,
            light_emission: mat.light_emission,
            tint: mat.tint,
            shade,
            pass: mat.pass,
            kind,
            side,
        }
    }

    let (width, height) = (width as f32, height as f32);
    let shade = |mat: &CapturedMaterial, normal: Vec3| {
        mat.shade
            .map_or_else(|| shade_for(normal.normalized(), lights), |dir| shades[dir as usize])
    };

    let mut draws: Vec<(usize, &Draw)> = cap.draws.iter().enumerate().collect();
    draws.sort_by_key(|(_, draw)| draw.order);

    let mut projected = 0;
    for (idx, draw) in draws {
        let draw_affine = view.after(&to_affine(draw.pose));
        match draw.geometry {
            DrawGeometry::Model { material, parts } => {
                let mat = &materials[usize::from(material)];
                let pixels = draw_affine.after(&Affine {
                    linear: Mat3::from_nonuniform_scale(Vec3::broadcast(1.0 / 16.0)),
                    translation: Vec3::zero(),
                });
                for part in parts {
                    let world = pixels.after(&to_affine(part.pose));
                    let handedness = world.linear.determinant().signum();
                    let normals = normal_matrix(world.linear);

                    for cube in part.cubes {
                        projected += 1;
                        let corners: [[f32; 3]; 8] = std::array::from_fn(|i| {
                            let pick = |bit: usize, axis: usize| {
                                if i & bit == 0 { cube.from[axis] } else { cube.to[axis] }
                            };
                            to_screen(world.apply(Vec3::new(pick(1, 0), pick(2, 1), pick(4, 2))), width, height)
                        });

                        for face in cube.faces {
                            let dir = Direction::from(face.direction);
                            let [p0, p1, p2] = FACE_CORNERS[dir as usize];
                            let quad_corners = [corners[p0], corners[p1], corners[p2]];
                            let det = edge_det(&quad_corners);

                            let side = if -OUTWARD[dir as usize] * handedness * det > 0.0 {
                                Side::Front
                            } else {
                                Side::Back
                            };
                            if det == 0.0 || (side == Side::Back && mat.cull) {
                                continue;
                            }

                            let normal = normals * dir.unit();
                            let surface = to_surface(mat, shade(mat, normal), QuadKind::Parallelogram, side);
                            out.push(ScreenQuad::new(quad_corners, det, face.uvs, surface))
                        }
                    }
                }
            }
            DrawGeometry::BlockModel { quads } => {
                let handedness = draw_affine.linear.determinant().signum();
                let normals = normal_matrix(draw_affine.linear);
                for quad in quads {
                    projected += 1;
                    let mat = &materials[usize::from(quad.material)];
                    let [p0, p1, p2] = quad.positions.map(Vec3::from);
                    let screen = [p0, p1, p2].map(|p| to_screen(draw_affine.apply(p), width, height));
                    let [uv0, uv1, uv2] = quad.uvs;

                    let side = if -handedness * edge_det(&screen) > 0.0 {
                        Side::Front
                    } else {
                        Side::Back
                    };
                    let (corners, uvs, kind) = match quad.kind {
                        CapQuadKind::Parallelogram => {
                            ([screen[1], screen[0], screen[2]], [uv1, uv0, uv2], QuadKind::Parallelogram)
                        }
                        CapQuadKind::Triangle => (screen, quad.uvs, QuadKind::Triangle),
                    };
                    let det = edge_det(&corners);
                    if det == 0.0 || (side == Side::Back && mat.cull) {
                        continue;
                    }

                    let normal = normals * (p1 - p0).cross(p2 - p0);
                    out.push(ScreenQuad::new(
                        corners,
                        det,
                        uvs,
                        to_surface(mat, shade(mat, normal), kind, side),
                    ))
                }
            }
            DrawGeometry::Effect { quads, .. } => {
                let handedness = draw_affine.linear.determinant().signum();
                for corners in quads {
                    projected += 1;
                    let p @ [p0, p1, p2] = corners.map(|p| to_screen(draw_affine.apply(Vec3::from(p)), width, height));
                    if -handedness * edge_det(&p) <= 0.0 {
                        continue;
                    }

                    let corners = [p1, p0, p2];
                    let surface = Surface {
                        // TODO enum for these since theyre mutually exclusive
                        sprite: missing_sprite().clone(),
                        shader: shaders[idx].clone(),
                        light_emission: 0,
                        tint: u32::MAX,
                        shade: 1.0,
                        pass: PassKind::Opaque,
                        kind: QuadKind::Parallelogram,
                        side: Side::Front,
                    };
                    out.push(ScreenQuad::new(corners, edge_det(&corners), [[0.0; 2]; 3], surface))
                }
            }
        }
    }

    projected
}

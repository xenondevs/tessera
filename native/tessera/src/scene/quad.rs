use super::rasterize::{PassKind, QuadKind, Shader, Side};
use crate::direction::Direction;
use crate::direction::Quadrant;
use crate::resource::blockstate::ModelState;
use crate::resource::model::Transform;
use crate::resource::model::element::{Element, Face, ShadeDirection};
use crate::resource::texture::sprite::{Sprite, missing_sprite};
use crate::util::FastHashMap;
use std::sync::Arc;
use ultraviolet::{Mat3, Vec2, Vec3};

/// Corner index bits: bit-0 = x, bit-1 = y, bit-2 = z
/// todo, change to Direction::ALL map once https://github.com/rust-lang/rust/issues/143874 is stable
pub(crate) const FACE_CORNERS: [[usize; 4]; 6] = [
    [3, 1, 0, 2], // north
    [7, 5, 1, 3], // east
    [6, 4, 5, 7], // south
    [2, 0, 4, 6], // west
    [2, 6, 7, 3], // up
    [4, 0, 1, 5], // down
];

const SUBPIXEL: f32 = 256.0;

#[derive(Clone, Debug)]
pub struct ScreenQuad {
    pub origin: [f32; 2],
    pub edges: [[f32; 2]; 2],
    pub inverse: [f32; 4],
    pub origin_depth: f32,
    pub depth_gradient: [f32; 2],
    pub uv_origin: [f32; 2],
    pub uv_gradient: [[f32; 2]; 2],
    pub sprite: Arc<Sprite>,
    pub shader: Shader,
    pub light_emission: u8,
    pub tint: u32,
    pub shade: f32,
    pub pass: PassKind,
    pub kind: QuadKind,
    pub side: Side,
}

pub(crate) struct Surface {
    pub sprite: Arc<Sprite>,
    pub shader: Shader,
    pub light_emission: u8,
    pub tint: u32,
    pub shade: f32,
    pub pass: PassKind,
    pub kind: QuadKind,
    pub side: Side,
}

impl ScreenQuad {
    pub(crate) fn new(corners: [[f32; 3]; 3], det: f32, uvs: [[f32; 2]; 3], surface: Surface) -> Self {
        let [origin, end_u, end_v] = corners;
        let edge_u = [end_u[0] - origin[0], end_u[1] - origin[1]];
        let edge_v = [end_v[0] - origin[0], end_v[1] - origin[1]];
        let inv_det = 1.0 / det;
        let [uv_origin, uv_u, uv_v] = uvs;
        Self {
            origin: [origin[0], origin[1]],
            edges: [edge_u, edge_v],
            inverse: [
                edge_v[1] * inv_det,
                -edge_v[0] * inv_det,
                -edge_u[1] * inv_det,
                edge_u[0] * inv_det,
            ],
            origin_depth: origin[2],
            depth_gradient: [end_u[2] - origin[2], end_v[2] - origin[2]],
            uv_origin,
            uv_gradient: [
                [uv_u[0] - uv_origin[0], uv_u[1] - uv_origin[1]],
                [uv_v[0] - uv_origin[0], uv_v[1] - uv_origin[1]],
            ],
            shader: surface.shader,
            sprite: surface.sprite,
            light_emission: surface.light_emission,
            tint: surface.tint,
            shade: surface.shade,
            pass: surface.pass,
            kind: surface.kind,
            side: surface.side,
        }
    }

    /// Returns false if snapping collapsed the quad
    pub(crate) fn rescale(&mut self, rescale: Rescale) -> bool {
        let corner = |offset: [f32; 2]| {
            let moved = rescale.apply([self.origin[0] + offset[0], self.origin[1] + offset[1]]);
            [subpixel_snap(moved[0]), subpixel_snap(moved[1])]
        };
        let origin = corner([0.0, 0.0]);
        let end_u = corner(self.edges[0]);
        let end_v = corner(self.edges[1]);
        let edge_u = [end_u[0] - origin[0], end_u[1] - origin[1]];
        let edge_v = [end_v[0] - origin[0], end_v[1] - origin[1]];
        let inv_det = 1.0 / (edge_u[0] * edge_v[1] - edge_u[1] * edge_v[0]);
        if !inv_det.is_finite() {
            return false;
        }
        self.origin = origin;
        self.edges = [edge_u, edge_v];
        self.inverse = [
            edge_v[1] * inv_det,
            -edge_v[0] * inv_det,
            -edge_u[1] * inv_det,
            edge_u[0] * inv_det,
        ];
        true
    }
}

#[inline(always)]
pub(crate) fn edge_det(corners: &[[f32; 3]; 3]) -> f32 {
    let [origin, end_u, end_v] = corners;
    (end_u[0] - origin[0]) * (end_v[1] - origin[1]) - (end_u[1] - origin[1]) * (end_v[0] - origin[0])
}

#[derive(Copy, Clone)]
pub(crate) struct Rescale {
    zoom: f32,
    offset: [f32; 2],
}

impl Rescale {
    pub(crate) fn fit(quads: &[ScreenQuad], width: f32, height: f32, margin: f32) -> Rescale {
        let (mut min, mut max) = (Vec2::broadcast(f32::MAX), Vec2::broadcast(f32::MIN));
        for quad in quads {
            let origin = Vec2::from(quad.origin);
            let [u, v] = quad.edges.map(Vec2::from);
            let corners = [origin, origin + u, origin + v, origin + u + v];
            let count = match quad.kind {
                QuadKind::Parallelogram => 4,
                QuadKind::Triangle => 3,
            };
            for pos in &corners[..count] {
                min = min.min_by_component(*pos);
                max = max.max_by_component(*pos);
            }
        }

        let span = max - min;
        let fill = 1.0 - 2.0 * margin;
        let zoom_x = width * fill / span.x.max(f32::EPSILON);
        let zoom_y = height * fill / span.y.max(f32::EPSILON);
        let zoom = zoom_x.min(zoom_y);
        let center = (min + max) * 0.5;
        Rescale {
            zoom,
            offset: [width * 0.5 - center.x * zoom, height * 0.5 - center.y * zoom],
        }
    }

    fn apply(&self, point: [f32; 2]) -> [f32; 2] {
        let [px, py] = point;
        let [ox, oy] = self.offset;
        [px * self.zoom + ox, py * self.zoom + oy]
    }
}

#[inline(always)]
fn subpixel_snap(v: f32) -> f32 {
    (v * SUBPIXEL).round() / SUBPIXEL
}

#[inline(always)]
pub(crate) fn to_screen(point: Vec3, width: f32, height: f32) -> [f32; 3] {
    let scale = width.min(height);
    [
        subpixel_snap(width * 0.5 + point.x * scale),
        subpixel_snap(height * 0.5 - point.y * scale),
        -point.z,
    ]
}

#[derive(Copy, Clone)]
pub struct Affine {
    pub linear: Mat3,
    pub translation: Vec3,
}

impl Affine {
    pub(crate) const fn identity() -> Self {
        Self {
            linear: Mat3::new(Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)),
            translation: Vec3::new(0.0, 0.0, 0.0),
        }
    }

    pub fn apply(&self, v: Vec3) -> Vec3 {
        self.linear * v + self.translation
    }

    pub(crate) fn after(&self, rhs: &Affine) -> Affine {
        Affine {
            linear: self.linear * rhs.linear,
            translation: self.linear * rhs.translation + self.translation,
        }
    }

    pub(crate) fn about(lin_mat: Mat3, pivot: Vec3) -> Affine {
        Affine { linear: lin_mat, translation: pivot - lin_mat * pivot }
    }

    pub(crate) fn gui(display: &Transform) -> Affine {
        let lin_mat = display_linear(display);
        Affine {
            linear: lin_mat,
            translation: display.translation - lin_mat * Vec3::broadcast(0.5),
        }
    }
}

const fn cos_sin(q: Quadrant) -> (f32, f32) {
    match q {
        Quadrant::R0 => (1.0, 0.0),
        Quadrant::R90 => (0.0, -1.0),
        Quadrant::R180 => (-1.0, 0.0),
        Quadrant::R270 => (0.0, 1.0),
    }
}

const fn rot_x(q: Quadrant) -> Mat3 {
    let (c, s) = cos_sin(q);
    Mat3::new(Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, c, s), Vec3::new(0.0, -s, c))
}

const fn rot_y(q: Quadrant) -> Mat3 {
    let (c, s) = cos_sin(q);
    Mat3::new(Vec3::new(c, 0.0, -s), Vec3::new(0.0, 1.0, 0.0), Vec3::new(s, 0.0, c))
}

const fn rot_z(q: Quadrant) -> Mat3 {
    let (c, s) = cos_sin(q);
    Mat3::new(Vec3::new(c, s, 0.0), Vec3::new(-s, c, 0.0), Vec3::new(0.0, 0.0, 1.0))
}

/// [order ref](https://mcsrc.dev/2/26.2/com/mojang/math/Quadrant#L57)
fn state_matrix(state: &ModelState) -> Mat3 {
    rot_z(state.z) * rot_y(state.y) * rot_x(state.x)
}

/// [ref](https://mcsrc.dev/2/26.2/net/minecraft/client/resources/model/cuboid/ItemTransform#L38-41)
pub fn display_linear(t: &Transform) -> Mat3 {
    let rot = Mat3::from_rotation_x(t.rotation.x.to_radians())
        * Mat3::from_rotation_y(t.rotation.y.to_radians())
        * Mat3::from_rotation_z(t.rotation.z.to_radians());
    rot * Mat3::from_nonuniform_scale(t.scale)
}

fn closest_direction(vec: Vec3) -> Option<Direction> {
    const NEAREST_ORDER: [Direction; 6] = [
        Direction::Down,
        Direction::Up,
        Direction::North,
        Direction::South,
        Direction::West,
        Direction::East,
    ];

    if !vec.x.is_finite() || !vec.y.is_finite() || !vec.z.is_finite() {
        return None;
    }
    let mut best = None;
    let mut closest = 0f32;
    for (d, unit) in NEAREST_ORDER.iter().map(|d| (d, d.unit())) {
        let dot = vec.dot(unit);
        if dot >= 0.0 && dot > closest {
            closest = dot;
            best = Some(*d);
        }
    }
    best
}

pub fn normal_matrix(mat: Mat3) -> Mat3 {
    let det = mat.determinant();
    if det.abs() < 1e-9 {
        Mat3::identity()
    } else {
        mat.inversed().transposed()
    }
}

/// [ref](https://mcsrc.dev/1/26.2/net/minecraft/core/BlockMath#L13)
fn uv_local_to_global(dir: Direction) -> Mat3 {
    match dir {
        Direction::North => rot_y(Quadrant::R180),
        Direction::East => rot_y(Quadrant::R270),
        Direction::South => Mat3::identity(),
        Direction::West => rot_y(Quadrant::R90),
        Direction::Up => rot_x(Quadrant::R90),
        Direction::Down => rot_x(Quadrant::R270),
    }
}

fn uv_lock_matrix(state_mat: Mat3, face: Direction) -> Option<Mat3> {
    let action = state_mat * uv_local_to_global(face);
    let new_side = closest_direction(action * Vec3::unit_z())?;
    // pure rotations, so inverse == transpose
    Some(action.transposed() * uv_local_to_global(new_side))
}

/// [order ref](https://mcsrc.dev/2/26.2/net/minecraft/client/resources/model/cuboid/CuboidFace#L76)
/// (min, min), (min, max), (max, max), (max, min)
fn uv_corners(face: &Face, lock: Option<Mat3>) -> [[f32; 2]; 4] {
    let [u0, v0, u1, v1] = face.uv;
    let mut corners = [[u0, v0], [u0, v1], [u1, v1], [u1, v0]];
    if let Some(lock) = lock {
        for corner in corners.iter_mut() {
            let uv = lock * Vec3::new(corner[0] - 0.5, corner[1] - 0.5, 0.0);
            *corner = [uv.x + 0.5, uv.y + 0.5];
        }
    }
    corners
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn project(
    elements: &[Element],
    textures: &FastHashMap<String, Arc<Sprite>>,
    tints: &[u32],
    state: &ModelState,
    view: &Affine,
    shades: &[f32; 6],
    width: u32,
    height: u32,
    out: &mut Vec<ScreenQuad>,
) {
    let (width, height) = (width as f32, height as f32);
    let center = Vec3::broadcast(0.5);
    let state_mat = state_matrix(state);
    let world = view.after(&Affine::about(state_mat, center));

    let locks: [Option<Mat3>; 6] = std::array::from_fn(|i| {
        state
            .uv_lock
            .then(|| uv_lock_matrix(state_mat, Direction::ALL[i]))
            .flatten()
    });

    for el in elements {
        let elem_aff = match &el.rotation {
            Some(rot) => Affine::about(rot.matrix, rot.origin),
            None => Affine::identity(),
        };
        let mat = world.after(&elem_aff);

        let corners: [[f32; 3]; 8] = std::array::from_fn(|i| {
            let v = Vec3::new(
                if i & 1 == 0 { el.from.x } else { el.to.x },
                if i & 2 == 0 { el.from.y } else { el.to.y },
                if i & 4 == 0 { el.from.z } else { el.to.z },
            );
            to_screen(mat.apply(v), width, height)
        });

        let normal_mat = normal_matrix(state_mat * elem_aff.linear);
        for (i, face) in el.faces.iter().enumerate() {
            let Some(face) = face else { continue };

            let facing = Direction::ALL[i];
            let slots = FACE_CORNERS[i];

            let shift = face.rotation as usize;
            let origin_slot = (4 - shift) % 4;
            let quad_corners = [
                corners[slots[origin_slot]],           // uv (0,0) after rotation
                corners[slots[(origin_slot + 3) % 4]], // uv (1,0)
                corners[slots[(origin_slot + 1) % 4]], // uv (0,1)
            ];
            let det = edge_det(&quad_corners);
            if det <= 0.0 {
                continue;
            }

            let uv = uv_corners(face, locks[i]);
            let shade = match el.shade_direction {
                ShadeDirection::Override(dir) => dir,
                ShadeDirection::Actual => closest_direction(normal_mat * facing.unit()).unwrap_or(Direction::Up),
            };
            let sprite = textures.get(&face.texture).unwrap_or(missing_sprite()).clone();
            let surface = Surface {
                pass: sprite.blend.into(),
                sprite,
                shader: Shader::Sprite,
                light_emission: el.light_emission,
                tint: usize::try_from(face.tint_index)
                    .ok()
                    .and_then(|i| tints.get(i).copied())
                    .unwrap_or(u32::MAX),
                shade: shades[shade as usize],
                kind: QuadKind::Parallelogram,
                // back faces are culled above
                side: Side::Front,
            };

            out.push(ScreenQuad::new(quad_corners, det, [uv[0], uv[3], uv[1]], surface));
        }
    }
}

#[inline(always)]
fn face_visible(view: &Affine, p0: Vec3, p1: Vec3, p2: Vec3, sw: f32, sh: f32) -> bool {
    let corners = [
        to_screen(view.apply(p0), sw, sh),
        to_screen(view.apply(p1), sw, sh),
        to_screen(view.apply(p2), sw, sh),
    ];
    edge_det(&corners) > 0.0
}

/// Projects a 2D generated item sprite as a 1/16-block-thick extruded 3D mesh
pub(crate) fn project_extruded(
    sprite: Arc<Sprite>,
    view: &Affine,
    shades: &[f32; 6],
    width: u32,
    height: u32,
    out: &mut Vec<ScreenQuad>,
) {
    const Z_MIN: f32 = 7.5 / 16.0;
    const Z_MAX: f32 = 8.5 / 16.0;

    let (sw, sh) = (width as f32, height as f32);
    let (tw, th) = (sprite.width as usize, sprite.height as usize);
    if tw == 0 || th == 0 {
        return;
    }
    let (fw, fh) = (tw as f32, th as f32);
    let pass: PassKind = sprite.blend.into();

    let mut push = |p0: Vec3, p1: Vec3, p2: Vec3, uvs: [[f32; 2]; 3], dir: Direction| {
        let corners = [
            to_screen(view.apply(p0), sw, sh),
            to_screen(view.apply(p1), sw, sh),
            to_screen(view.apply(p2), sw, sh),
        ];
        let det = edge_det(&corners);
        if det <= 0.0 {
            return;
        }
        let surface = Surface {
            pass,
            sprite: sprite.clone(),
            shader: Shader::Sprite,
            light_emission: 0,
            tint: u32::MAX,
            shade: shades[dir as usize],
            kind: QuadKind::Parallelogram,
            side: Side::Front,
        };
        out.push(ScreenQuad::new(corners, det, uvs, surface));
    };

    // Front (+Z / South) and Back (-Z / North) faces
    push(
        Vec3::new(0.0, 1.0, Z_MAX),
        Vec3::new(1.0, 1.0, Z_MAX),
        Vec3::new(0.0, 0.0, Z_MAX),
        [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
        Direction::South,
    );
    push(
        Vec3::new(1.0, 1.0, Z_MIN),
        Vec3::new(0.0, 1.0, Z_MIN),
        Vec3::new(1.0, 0.0, Z_MIN),
        [[1.0, 0.0], [0.0, 0.0], [1.0, 1.0]],
        Direction::North,
    );

    // with ortho projections, at most one of Up/Down and one of West/East can face the camera
    let show_up = face_visible(
        view,
        Vec3::new(0.0, 1.0, Z_MIN),
        Vec3::new(1.0, 1.0, Z_MIN),
        Vec3::new(0.0, 1.0, Z_MAX),
        sw,
        sh,
    );
    let show_down = !show_up
        && face_visible(
            view,
            Vec3::new(0.0, 0.0, Z_MAX),
            Vec3::new(1.0, 0.0, Z_MAX),
            Vec3::new(0.0, 0.0, Z_MIN),
            sw,
            sh,
        );
    let show_west = face_visible(
        view,
        Vec3::new(0.0, 1.0, Z_MIN),
        Vec3::new(0.0, 1.0, Z_MAX),
        Vec3::new(0.0, 0.0, Z_MIN),
        sw,
        sh,
    );
    let show_east = !show_west
        && face_visible(
            view,
            Vec3::new(1.0, 1.0, Z_MAX),
            Vec3::new(1.0, 1.0, Z_MIN),
            Vec3::new(1.0, 0.0, Z_MAX),
            sw,
            sh,
        );

    if !show_up && !show_down && !show_west && !show_east {
        return;
    }

    // Pack alpha != 0 into row bitmasks (stack-allocated for sprites up to 64x64)
    let words_per_row = tw.div_ceil(64);
    let total_words = th * words_per_row;
    let mut stack_rows;
    let mut heap_rows;
    let rows: &mut [u64] = if total_words <= 64 {
        stack_rows = [0u64; 64];
        &mut stack_rows[..total_words]
    } else {
        heap_rows = vec![0u64; total_words];
        &mut heap_rows
    };

    let pixels = sprite.image.as_raw().as_chunks::<4>().0;
    for y in 0..th {
        let row_px = &pixels[y * tw..(y + 1) * tw];
        let row_bits = &mut rows[y * words_per_row..(y + 1) * words_per_row];
        for (w_idx, chunk) in row_px.chunks(64).enumerate() {
            let mut bits = 0u64;
            let (groups, rest) = chunk.as_chunks::<16>();
            for (g, group) in groups.iter().enumerate() {
                let mut mask = 0u16;
                for (b, px) in group.iter().enumerate() {
                    mask |= u16::from(u32::from_le_bytes(*px) & 0xFF00_0000 != 0) << b;
                }
                bits |= u64::from(mask) << (g * 16);
            }
            let base = groups.len() * 16;
            for (b, px) in rest.iter().enumerate() {
                bits |= u64::from(px[3] != 0) << (base + b);
            }
            row_bits[w_idx] = bits;
        }
    }

    // Horizontal edge strips
    if show_up || show_down {
        let (dir, y_off, z0, z1) = if show_up {
            (Direction::Up, 0usize, Z_MIN, Z_MAX)
        } else {
            (Direction::Down, 1usize, Z_MAX, Z_MIN)
        };
        for y in 0..th {
            let v_mid = (y as f32 + 0.5) / fh;
            let wy = 1.0 - (y + y_off) as f32 / fh;
            let cur_row = &rows[y * words_per_row..(y + 1) * words_per_row];
            let adj_row = if show_up {
                y.checked_sub(1)
                    .map(|py| &rows[py * words_per_row..(py + 1) * words_per_row])
            } else if y + 1 < th {
                Some(&rows[(y + 1) * words_per_row..(y + 2) * words_per_row])
            } else {
                None
            };

            let mut run_start: Option<usize> = None;
            for (w_idx, &cur) in cur_row.iter().enumerate() {
                let adj = adj_row.map_or(0, |r| r[w_idx]);
                let mut edges = cur & !adj;
                let base_x = w_idx * 64;
                if let Some(start) = run_start {
                    if edges & 1 == 1 {
                        let run = edges.trailing_ones() as usize;
                        if run == 64 && w_idx + 1 < words_per_row {
                            continue;
                        }
                        let end = (base_x + run).min(tw);
                        let (u0, u1) = (start as f32 / fw, end as f32 / fw);
                        push(
                            Vec3::new(u0, wy, z0),
                            Vec3::new(u1, wy, z0),
                            Vec3::new(u0, wy, z1),
                            [[u0, v_mid], [u1, v_mid], [u0, v_mid]],
                            dir,
                        );
                        run_start = None;
                        edges = edges.wrapping_add(1) & edges;
                    } else {
                        let (u0, u1) = (start as f32 / fw, base_x as f32 / fw);
                        push(
                            Vec3::new(u0, wy, z0),
                            Vec3::new(u1, wy, z0),
                            Vec3::new(u0, wy, z1),
                            [[u0, v_mid], [u1, v_mid], [u0, v_mid]],
                            dir,
                        );
                        run_start = None;
                    }
                }
                while edges != 0 {
                    let s = edges.trailing_zeros() as usize;
                    let len = (edges >> s).trailing_ones() as usize;
                    if s + len == 64 && w_idx + 1 < words_per_row {
                        run_start = Some(base_x + s);
                        break;
                    }
                    let u0 = (base_x + s) as f32 / fw;
                    let u1 = (base_x + s + len) as f32 / fw;
                    push(
                        Vec3::new(u0, wy, z0),
                        Vec3::new(u1, wy, z0),
                        Vec3::new(u0, wy, z1),
                        [[u0, v_mid], [u1, v_mid], [u0, v_mid]],
                        dir,
                    );
                    edges = edges.wrapping_add(edges.isolate_lowest_one()) & edges;
                }
            }
            if let Some(start) = run_start {
                let (u0, u1) = (start as f32 / fw, 1.0);
                push(
                    Vec3::new(u0, wy, z0),
                    Vec3::new(u1, wy, z0),
                    Vec3::new(u0, wy, z1),
                    [[u0, v_mid], [u1, v_mid], [u0, v_mid]],
                    dir,
                );
            }
        }
    }

    // Vertical edge strips
    if show_west || show_east {
        let (dir, x_off, z0, z1) = if show_west {
            (Direction::West, 0usize, Z_MIN, Z_MAX)
        } else {
            (Direction::East, 1usize, Z_MAX, Z_MIN)
        };
        let mut stack_active;
        let mut heap_active;
        let active: &mut [u32] = if tw <= 64 {
            stack_active = [u32::MAX; 64];
            &mut stack_active[..tw]
        } else {
            heap_active = vec![u32::MAX; tw];
            &mut heap_active
        };

        let mut stack_prev;
        let mut heap_prev;
        let prev_edges: &mut [u64] = if words_per_row <= 1 {
            stack_prev = [0u64; 1];
            &mut stack_prev[..words_per_row]
        } else {
            heap_prev = vec![0u64; words_per_row];
            &mut heap_prev
        };

        for y in 0..th {
            let cur_row = &rows[y * words_per_row..(y + 1) * words_per_row];
            for (w_idx, &cur) in cur_row.iter().enumerate() {
                let edge_word = if show_west {
                    let prev_bit = if w_idx > 0 { cur_row[w_idx - 1] >> 63 } else { 0 };
                    cur & !((cur << 1) | prev_bit)
                } else {
                    let next_bit = if w_idx + 1 < words_per_row {
                        (cur_row[w_idx + 1] & 1) << 63
                    } else {
                        0
                    };
                    cur & !((cur >> 1) | next_bit)
                };
                let prev = prev_edges[w_idx];
                prev_edges[w_idx] = edge_word;

                let base_x = w_idx * 64;
                let mut started = edge_word & !prev;
                while started != 0 {
                    let bit = started.trailing_zeros() as usize;
                    active[base_x + bit] = y as u32;
                    started &= started - 1;
                }
                let mut ended = prev & !edge_word;
                while ended != 0 {
                    let bit = ended.trailing_zeros() as usize;
                    let x = base_x + bit;
                    let start = active[x] as usize;
                    let u_mid = (x as f32 + 0.5) / fw;
                    let wx = (x + x_off) as f32 / fw;
                    let (v0, v1) = (start as f32 / fh, y as f32 / fh);
                    push(
                        Vec3::new(wx, 1.0 - v0, z0),
                        Vec3::new(wx, 1.0 - v0, z1),
                        Vec3::new(wx, 1.0 - v1, z0),
                        [[u_mid, v0], [u_mid, v0], [u_mid, v1]],
                        dir,
                    );
                    active[x] = u32::MAX;
                    ended &= ended - 1;
                }
            }
        }
        for (w_idx, &rem) in prev_edges.iter().enumerate() {
            let mut rem = rem;
            let base_x = w_idx * 64;
            while rem != 0 {
                let bit = rem.trailing_zeros() as usize;
                let x = base_x + bit;
                let start = active[x] as usize;
                let u_mid = (x as f32 + 0.5) / fw;
                let wx = (x + x_off) as f32 / fw;
                let (v0, v1) = (start as f32 / fh, 1.0);
                push(
                    Vec3::new(wx, 1.0 - v0, z0),
                    Vec3::new(wx, 1.0 - v0, z1),
                    Vec3::new(wx, 1.0 - v1, z0),
                    [[u_mid, v0], [u_mid, v0], [u_mid, v1]],
                    dir,
                );
                rem &= rem - 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarter_turns_preserve_pivot_and_distances() {
        let pivot = Vec3::new(0.25, 0.5, 0.75);
        let point = Vec3::new(-1.0, 3.25, 2.0);
        for rotation in [rot_x, rot_y, rot_z] {
            let turn = Affine::about(rotation(Quadrant::R90), pivot);
            assert_eq!(turn.apply(pivot), pivot);
            assert_eq!((turn.apply(point) - pivot).mag(), (point - pivot).mag());
            let half = turn.after(&turn);
            assert_eq!(half.apply(point), Affine::about(rotation(Quadrant::R180), pivot).apply(point));
            assert_eq!(half.after(&half).apply(point), point);
        }
    }

    #[test]
    fn uv_lock_restores_the_destination_frame_for_every_cube_rotation() {
        use Quadrant::*;
        let angles = [R0, R90, R180, R270];
        let mut rotations = Vec::new();
        for x in angles {
            for y in angles {
                for z in angles {
                    let rotation = rot_z(z) * rot_y(y) * rot_x(x);
                    if !rotations.contains(&rotation) {
                        rotations.push(rotation);
                    }
                }
            }
        }
        assert_eq!(rotations.len(), 24);
        for rotation in rotations {
            for face in Direction::ALL {
                let frame = uv_local_to_global(face);
                assert_eq!(frame * Vec3::unit_z(), face.unit());
                let normal = rotation * face.unit();
                let destination = Direction::ALL.into_iter().find(|d| d.unit() == normal).unwrap();
                let lock = uv_lock_matrix(rotation, face).unwrap();
                assert!(angles.map(rot_z).contains(&lock));
                assert_eq!(rotation * frame * lock, uv_local_to_global(destination));
                assert_eq!(uv_lock_matrix(rotation.transposed(), destination).unwrap(), lock.transposed());
            }
        }
    }

    #[test]
    fn transformed_normals_remain_perpendicular_under_nonuniform_scaling() {
        let u = Vec3::new(1.0, 2.0, -1.0);
        let v = Vec3::new(-1.0, 1.0, 3.0);
        for scale in [Vec3::new(0.25, 2.0, 8.0), Vec3::new(-3.0, 0.5, 1.0)] {
            let transform = Mat3::from_rotation_y(0.73) * Mat3::from_nonuniform_scale(scale);
            let normal = (normal_matrix(transform) * u.cross(v)).normalized();
            for tangent in [u, v] {
                assert!(normal.dot((transform * tangent).normalized()).abs() < 1e-6);
            }
        }
    }
}

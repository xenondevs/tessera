use super::*;
use crate::resource::texture::sprite::Sprite;
use crate::scene::quad::{Surface, edge_det};
use image::Rgba;

fn primitive(corners: [[f32; 3]; 3], kind: QuadKind, image: RgbaImage) -> ScreenQuad {
    let sprite = Arc::new(Sprite::from_image(Arc::new(image)));
    let surface = Surface {
        pass: sprite.blend.into(),
        sprite,
        shader: Shader::Sprite,
        light_emission: 0,
        tint: u32::MAX,
        shade: 1.0,
        kind,
        side: Side::Front,
    };
    ScreenQuad::new(corners, edge_det(&corners), [[0., 0.], [1., 0.], [0., 1.]], surface)
}

fn plane(depth: f32, color: [u8; 4]) -> ScreenQuad {
    primitive(
        [[0., 0., depth], [8., 0., depth], [0., 8., depth]],
        QuadKind::Parallelogram,
        RgbaImage::from_pixel(1, 1, Rgba(color)),
    )
}

#[test]
fn spans_match_integer_edge_tests_at_pixel_centers() {
    // Half-pixel coordinates. Power-of-two determinants keep the inverse exact in f32,
    // including samples exactly on a closed edge.
    let cross = |[x, y]: [i32; 2], [u, v]: [i32; 2]| x * v - y * u;
    let edges = [[16, 0], [0, 16], [-8, 8], [8, 8], [16, 8], [-4, -2], [0, -4], [2, 0]];
    for u in edges {
        for v in edges {
            let det = cross(u, v);
            if !det.unsigned_abs().is_power_of_two() {
                continue;
            }
            for [ox, oy] in [[0, 0], [1, 1], [9, 9], [-7, 5], [19, 12], [4, -6], [34, 42]] {
                let corner = |[x, y]: [i32; 2]| [(ox + x) as f32 / 2., (oy + y) as f32 / 2., 0.];
                let corners = [corner([0, 0]), corner(u), corner(v)];
                for kind in [QuadKind::Triangle, QuadKind::Parallelogram] {
                    let quad = primitive(corners, kind, RgbaImage::from_pixel(1, 1, Rgba([255; 4])));
                    let actual = render_image(11, 9, &mut [quad], false);
                    for (x, y, pixel) in actual.enumerate_pixels() {
                        let p = [2 * x as i32 + 1 - ox, 2 * y as i32 + 1 - oy];
                        let s = cross(p, v) * det.signum();
                        let t = cross(u, p) * det.signum();
                        let inside = s >= 0
                            && t >= 0
                            && match kind {
                                QuadKind::Triangle => s + t <= det.abs(),
                                QuadKind::Parallelogram => s.max(t) <= det.abs(),
                            };
                        assert_eq!(pixel[3] != 0, inside, "{kind:?} {corners:?} at ({x},{y})");
                    }
                }
            }
        }
    }
}

#[test]
fn crossing_opaque_planes_resolve_per_pixel_in_both_orders() {
    let mut red = plane(0., [255, 0, 0, 255]);
    red.depth_gradient = [1., 0.];
    let blue = plane(0.5, [0, 0, 255, 255]);
    for mut quads in [[red.clone(), blue.clone()], [blue, red]] {
        let image = render_image(8, 8, &mut quads, true);
        for (x, _, p) in image.enumerate_pixels() {
            assert_eq!(p.0, if x < 4 { [255, 0, 0, 255] } else { [0, 0, 255, 255] });
        }
    }
}

#[test]
fn cutout_holes_leave_depth_open_for_translucent_pixels() {
    let mut cutout = plane(0., [0; 4]);
    cutout.sprite = Arc::new(Sprite::from_image(Arc::new(RgbaImage::from_fn(2, 1, |x, _| {
        if x == 0 { Rgba([255, 0, 0, 255]) } else { Rgba([0; 4]) }
    }))));
    cutout.pass = PassKind::Cutout(AlphaCutout::Visible);
    let mut quads = [cutout, plane(0.25, [0, 255, 0, 128]), plane(0.5, [0, 0, 255, 255])];
    let image = render_image(8, 8, &mut quads, true);
    for (x, _, p) in image.enumerate_pixels() {
        assert_eq!(p.0, if x < 4 { [255, 0, 0, 255] } else { [0, 128, 127, 255] });
    }
}

#[test]
fn translucent_layers_blend_back_to_front_at_equal_opaque_depth() {
    let near = plane(0., [255, 0, 0, 128]);
    let far = plane(1., [0, 255, 0, 128]);
    let base = plane(1., [0, 0, 255, 255]);
    for mut quads in [[near.clone(), far.clone(), base.clone()], [base, far, near]] {
        let image = render_image(8, 8, &mut quads, true);
        assert!(image.pixels().all(|p| p.0 == [128, 64, 63, 255]));
    }
}

#[test]
fn fixed_point_sampling_clamps_mirrored_uvs_at_both_ends() {
    // Exercise both the pre-shaded and per-sample paths.
    for height in [1, 32] {
        let texture = RgbaImage::from_fn(4, height, |x, _| Rgba([x as u8, 0, 0, 255]));
        let mut quad = primitive([[0., 0., 0.], [8., 0., 0.], [0., 8., 0.]], QuadKind::Parallelogram, texture);
        quad.uv_origin = [1.5, 0.];
        quad.uv_gradient[0] = [-2., 0.];
        let image = render_image(8, 8, &mut [quad], true);
        for (x, _, p) in image.enumerate_pixels() {
            assert_eq!(p.0, [[3, 3, 3, 2, 1, 0, 0, 0][x as usize], 0, 0, 255]);
        }
    }
}

#[test]
fn fitting_a_triangle_ignores_the_absent_fourth_corner() {
    use crate::scene::quad::Rescale;
    let mut triangle = primitive(
        [[-2., 1., 0.], [6., 1., 0.], [6., 5., 0.]],
        QuadKind::Triangle,
        RgbaImage::from_pixel(1, 1, Rgba([255; 4])),
    );
    let fit = Rescale::fit(std::slice::from_ref(&triangle), 80., 60., 0.125);
    assert!(triangle.rescale(fit));
    // True 8x4 footprint fits in a centered 60x30 rectangle.
    assert_eq!(triangle.origin, [10., 15.]);
    assert_eq!(triangle.edges, [[60., 0.], [60., 30.]]);
    let actual = render_image(80, 60, &mut [triangle], false);
    assert_eq!(actual.pixels().filter(|p| p[3] != 0).count(), 900);
}

#[test]
fn fitting_rejects_a_face_that_collapses_after_snapping() {
    use crate::scene::quad::Rescale;
    let full = plane(0., [255; 4]);
    let mut tiny = primitive(
        [[0., 0., 0.], [1. / 256., 0., 0.], [0., 1., 0.]],
        QuadKind::Parallelogram,
        RgbaImage::from_pixel(1, 1, Rgba([255; 4])),
    );
    let fit = Rescale::fit(&[full, tiny.clone()], 2., 2., 0.);
    assert!(!tiny.rescale(fit));
}

#[test]
fn horizontal_triangle_edge_stays_solid_despite_interior_roundoff() {
    // All five centers x=1.5 through 5.5 lie on the closed edge y=0.5.
    // Testing them separately in f32 would leave a hole at x=2.5, where
    // the rounded s + t is one ULP above 1. Trimming only the ends avoids it.
    let origin = 9.0 / 16.0;
    let triangle = primitive(
        [[origin, 0., 0.], [origin + 5., 0.5, 0.], [origin, 0.5, 0.]],
        QuadKind::Triangle,
        RgbaImage::from_fn(5, 1, |x, _| Rgba([x as u8 + 1, 0, 0, 255])),
    );
    let image = render_image(6, 1, &mut [triangle], false);
    let alpha: Vec<_> = image.pixels().map(|p| p[3]).collect();
    assert_eq!(alpha, [0, 255, 255, 255, 255, 255]);
    let texels: Vec<_> = image.pixels().map(|p| p[0]).collect();
    assert_eq!(texels, [0, 1, 2, 3, 4, 5]);
}

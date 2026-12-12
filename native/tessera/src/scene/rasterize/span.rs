use super::blend::{Pass, modulate};
use super::{Canvas, QuadKind};
use crate::scene::quad::ScreenQuad;
use crate::scene::shade::fixed_factors;

/// One texel in fixed-point 32.32 format
const FIXED_ONE: f64 = (1u64 << 32) as f64;

/// The span loop only vectorizes where the texel fetch can become a vec gather
const BRANCHLESS_SPANS: bool = cfg!(any(target_feature = "avx2", target_feature = "sve"));

pub(super) trait Coverage {
    fn inside(s: f32, t: f32) -> bool;
}

pub(super) struct Parallelogram;
pub(super) struct Triangle;

impl Coverage for Parallelogram {
    #[inline(always)]
    fn inside(s: f32, t: f32) -> bool {
        ((s - 0.5).abs() <= 0.5) & ((t - 0.5).abs() <= 0.5)
    }
}

impl Coverage for Triangle {
    #[inline(always)]
    fn inside(s: f32, t: f32) -> bool {
        (s >= 0.0) & (t >= 0.0) & (s + t <= 1.0)
    }
}

trait Source {
    /// Per-row state stepped per pixel
    type Cursor;

    fn cursor(&self, x: i32, y: i32, s: f32, t: f32) -> Self::Cursor;
    fn advance(&self, cursor: &mut Self::Cursor, count: usize);
    fn color(&self, cursor: &Self::Cursor) -> u32;
}

struct TexturedSource<F> {
    origin: [f64; 2],
    per_s: [f64; 2],
    per_t: [f64; 2],
    size: [f64; 2],
    /// Texels per pixel along a row, in 32.32
    per_x: [i64; 2],
    last: [i64; 2],
    stride: usize,
    texel: F,
}

impl<F: Fn(usize) -> u32> TexturedSource<F> {
    fn new(quad: &ScreenQuad, texel: F) -> Self {
        let tex = &*quad.sprite;
        let [ds_dx, _, dt_dx, _] = quad.inverse.map(f64::from);
        let [per_s, per_t] = quad.uv_gradient.map(|gradient| gradient.map(f64::from));
        let size = [tex.width as f64, tex.height as f64];
        Self {
            origin: quad.uv_origin.map(f64::from),
            per_s,
            per_t,
            size,
            per_x: [0, 1].map(|i| ((per_s[i] * ds_dx + per_t[i] * dt_dx) * size[i] * FIXED_ONE) as i64),
            last: [tex.width as i64 - 1, tex.height as i64 - 1],
            stride: tex.width as usize,
            texel,
        }
    }
}

impl<F: Fn(usize) -> u32> Source for TexturedSource<F> {
    type Cursor = [i64; 2];

    #[inline(always)]
    fn cursor(&self, _: i32, _: i32, s: f32, t: f32) -> Self::Cursor {
        let (s, t) = (s as f64, t as f64);
        [0, 1].map(|i| ((self.origin[i] + s * self.per_s[i] + t * self.per_t[i]) * self.size[i] * FIXED_ONE) as i64)
    }

    #[inline(always)]
    fn advance(&self, cursor: &mut Self::Cursor, count: usize) {
        cursor[0] += self.per_x[0] * count as i64;
        cursor[1] += self.per_x[1] * count as i64;
    }

    fn color(&self, &[u, v]: &Self::Cursor) -> u32 {
        let x = (u >> 32).clamp(0, self.last[0]) as usize;
        let y = (v >> 32).clamp(0, self.last[1]) as usize;
        (self.texel)(y * self.stride + x)
    }
}

#[inline(always)]
pub(super) fn bbox(quad: &ScreenQuad, width: u32, height: u32) -> (i32, i32, i32, i32) {
    // triangles have no (1, 1) corner
    let opposite = |axis: usize| match quad.kind {
        QuadKind::Parallelogram => quad.origin[axis] + quad.edges[0][axis] + quad.edges[1][axis],
        QuadKind::Triangle => quad.origin[axis],
    };
    let xs = [
        quad.origin[0],
        quad.origin[0] + quad.edges[0][0],
        quad.origin[0] + quad.edges[1][0],
        opposite(0),
    ];
    let ys = [
        quad.origin[1],
        quad.origin[1] + quad.edges[0][1],
        quad.origin[1] + quad.edges[1][1],
        opposite(1),
    ];

    let min_x = xs.iter().cloned().fold(f32::INFINITY, f32::min).floor().max(0.0) as i32;
    let min_y = ys.iter().cloned().fold(f32::INFINITY, f32::min).floor().max(0.0) as i32;
    let max_x = xs.into_iter().fold(f32::NEG_INFINITY, f32::max).ceil().min(width as f32) as i32;
    let max_y = ys.into_iter().fold(f32::NEG_INFINITY, f32::max).ceil().min(height as f32) as i32;

    (min_x, min_y, max_x, max_y)
}

/// Per-row span window
#[inline(always)]
fn window(start: f32, step: f32, n: i32) -> (i32, i32) {
    if step == 0.0 {
        return if (0.0..=1.0).contains(&start) { (0, n) } else { (0, 0) };
    }
    let (cross_lo, cross_hi) = (-start / step, (1.0 - start) / step);
    let (enter, exit) = if step > 0.0 {
        (cross_lo, cross_hi)
    } else {
        (cross_hi, cross_lo)
    };
    // saturate padding to match saturating float-to-int cast
    (
        (enter as i32).saturating_sub(1).max(0),
        (exit as i32).saturating_add(2).min(n),
    )
}

#[inline(always)]
fn for_each_span<C: Coverage>(
    quad: &ScreenQuad,
    (min_x, min_y, max_x, max_y): (i32, i32, i32, i32),
    mut body: impl FnMut(i32, i32, usize, usize, f32, f32),
) {
    let [ds_dx, ds_dy, dt_dx, dt_dy] = quad.inverse;
    let width = max_x - min_x;

    for y in min_y..max_y {
        let delta_y = y as f32 + 0.5 - quad.origin[1];
        let base_x = min_x as f32 + 0.5 - quad.origin[0];
        let (s_lo, s_hi) = window(ds_dx * base_x + ds_dy * delta_y, ds_dx, width);
        let (t_lo, t_hi) = window(dt_dx * base_x + dt_dy * delta_y, dt_dx, width);
        let (lo, hi) = (s_lo.max(t_lo), s_hi.min(t_hi));
        if lo >= hi {
            continue;
        }

        let start = min_x + lo;
        let delta_x = start as f32 + 0.5 - quad.origin[0];
        let s0 = ds_dx * delta_x + ds_dy * delta_y;
        let t0 = dt_dx * delta_x + dt_dy * delta_y;
        let covered = |i: usize| C::inside(s0 + i as i32 as f32 * ds_dx, t0 + i as i32 as f32 * dt_dx);

        let (mut first, mut end) = (0, (hi - lo) as usize);
        while first < end && !covered(first) {
            first += 1;
        }
        while end > first && !covered(end - 1) {
            end -= 1;
        }
        if first == end {
            continue;
        }

        body(y, start, first, end, s0, t0);
    }
}

pub(super) fn fill_tag<C: Coverage, const DEPTH: bool>(
    out: &mut Canvas,
    quad: &ScreenQuad,
    bounds: (i32, i32, i32, i32),
    tag: u32,
) {
    let [ds_dx, _, dt_dx, _] = quad.inverse;
    let (depth0, depth_s, depth_t) = (quad.origin_depth, quad.depth_gradient[0], quad.depth_gradient[1]);
    let d_step = ds_dx * depth_s + dt_dx * depth_t;

    for_each_span::<C>(quad, bounds, |y, start, first, end, s0, t0| {
        let row = (y as u32 * out.width) as usize + start as usize;
        let (from, to) = (row + first, row + end);
        let colors = &mut out.color[from..to];
        if DEPTH {
            let depths = &mut out.depth[from..to];
            let s_start = s0 + first as i32 as f32 * ds_dx;
            let t_start = t0 + first as i32 as f32 * dt_dx;
            let mut d = depth0 + s_start * depth_s + t_start * depth_t;
            for (color, stored) in colors.iter_mut().zip(depths.iter_mut()) {
                let write = d < *stored;
                *stored = if write { d } else { *stored };
                *color = if write { tag } else { *color };
                d += d_step;
            }
        } else {
            colors.fill(tag);
        }
    });
}

pub(super) fn rasterize<P: Pass, C: Coverage, const DEPTH: bool, const PREMUL: bool>(
    out: &mut Canvas,
    shaded: &mut Vec<u32>,
    quad: &ScreenQuad,
) {
    let bounds @ (min_x, min_y, max_x, max_y) = bbox(quad, out.width, out.height);
    if min_x >= max_x || min_y >= max_y {
        return;
    }
    let color_factors = fixed_factors(quad.shade, quad.tint);
    let source = quad.sprite.image.as_chunks::<4>().0;
    // SAFETY: for both lookups, TexturedSource clamps to the sprite's last texel
    if (max_x - min_x) * (max_y - min_y) >= source.len() as i32 {
        shaded.clear();
        shaded.extend(
            source
                .iter()
                .map(|texel| modulate::<PREMUL>(u32::from_le_bytes(*texel), color_factors)),
        );
        if P::BRANCHLESS && BRANCHLESS_SPANS {
            fill_branchless::<P, C, DEPTH, u32>(out, quad, bounds, shaded, |texel| texel);
        } else {
            let lookup = |texel: usize| *unsafe { shaded.get_unchecked(texel) };
            fill::<P, C, DEPTH>(out, quad, bounds, &TexturedSource::new(quad, lookup));
        }
    } else if P::BRANCHLESS && BRANCHLESS_SPANS {
        fill_branchless::<P, C, DEPTH, [u8; 4]>(out, quad, bounds, source, |texel| {
            modulate::<PREMUL>(u32::from_le_bytes(texel), color_factors)
        });
    } else {
        let lookup =
            |texel: usize| modulate::<PREMUL>(u32::from_le_bytes(*unsafe { source.get_unchecked(texel) }), color_factors);
        fill::<P, C, DEPTH>(out, quad, bounds, &TexturedSource::new(quad, lookup));
    }
}

struct Span {
    s0: f32,
    t0: f32,
    ds: f32,
    dt: f32,
    depth0: f32,
    depth_s: f32,
    depth_t: f32,
    /// Index of first pixel in colors/depths, relative to the pixel s0/t0 are sampled at
    first: usize,
    cursor: [i64; 2],
    per_x: [i64; 2],
    last: [i64; 2],
    stride: usize,
}

impl Span {
    #[inline(always)]
    fn at(&self, i: usize) -> (f32, f32) {
        (self.s0 + i as i32 as f32 * self.ds, self.t0 + i as i32 as f32 * self.dt)
    }
}

#[inline(always)]
fn span<P: Pass, const DEPTH: bool, T: Copy>(
    colors: &mut [u32],
    depths: &mut [f32],
    texels: &[T],
    shade: impl Fn(T) -> u32,
    span: &Span,
) {
    let mut cursor = [0, 1].map(|k| span.cursor[k] + span.first as i64 * span.per_x[k]);
    let mut texel = |i: usize| {
        let (s, t) = span.at(span.first + i);
        let x = (cursor[0] >> 32).clamp(0, span.last[0]) as usize;
        let y = (cursor[1] >> 32).clamp(0, span.last[1]) as usize;
        // SAFETY: clamped to the sprite's last texel, and texels holds the whole sprite
        let src = shade(*unsafe { texels.get_unchecked(y * span.stride + x) });
        cursor[0] += span.per_x[0];
        cursor[1] += span.per_x[1];
        (s, t, src)
    };
    if DEPTH {
        let len = colors.len().min(depths.len());
        let (colors, depths) = (&mut colors[..len], &mut depths[..len]);
        for i in 0..len {
            let (s, t, src) = texel(i);
            let depth = span.depth0 + s * span.depth_s + t * span.depth_t;
            let stored = depths[i];
            let write = P::keep(src) & P::depth_passes(depth, stored);
            if P::WRITES_DEPTH {
                depths[i] = if write { depth } else { stored };
            }
            colors[i] = if write { P::compose(src, colors[i]) } else { colors[i] };
        }
    } else {
        for (i, color) in colors.iter_mut().enumerate() {
            let (_, _, src) = texel(i);
            let write = P::keep(src);
            *color = if write { P::compose(src, *color) } else { *color };
        }
    }
}

fn fill_branchless<P: Pass, C: Coverage, const DEPTH: bool, T: Copy>(
    out: &mut Canvas,
    quad: &ScreenQuad,
    bounds: (i32, i32, i32, i32),
    texels: &[T],
    shade: impl Fn(T) -> u32 + Copy,
) {
    let source = TexturedSource::new(quad, |_: usize| 0);
    let [ds_dx, _, dt_dx, _] = quad.inverse;

    for_each_span::<C>(quad, bounds, |y, start, first, end, s0, t0| {
        let geometry = Span {
            s0,
            t0,
            ds: ds_dx,
            dt: dt_dx,
            depth0: quad.origin_depth,
            depth_s: quad.depth_gradient[0],
            depth_t: quad.depth_gradient[1],
            first,
            cursor: source.cursor(start, y, s0, t0),
            per_x: source.per_x,
            last: source.last,
            stride: source.stride,
        };
        let row = (y as u32 * out.width) as usize + start as usize;
        let (from, to) = (row + first, row + end);
        let depths: &mut [f32] = if DEPTH { &mut out.depth[from..to] } else { &mut [] };
        span::<P, DEPTH, T>(&mut out.color[from..to], depths, texels, shade, &geometry);
    });
}

fn fill<P: Pass, C: Coverage, const DEPTH: bool>(
    out: &mut Canvas,
    quad: &ScreenQuad,
    bounds: (i32, i32, i32, i32),
    source: &impl Source,
) {
    let [ds_dx, _, dt_dx, _] = quad.inverse;

    // Share endpoint trimming with branchless path. Evaluating s+t at every
    // interior pixel can punch single-ULP holes in a triangle edge
    for_each_span::<C>(quad, bounds, |y, start, first, end, s0, t0| {
        let mut cursor = source.cursor(start, y, s0, t0);
        // keep original fixed-point UV origin, even when span was clipped
        source.advance(&mut cursor, first);
        let row = (y as u32 * out.width) as usize + start as usize;
        for i in first..end {
            let s = s0 + i as i32 as f32 * ds_dx;
            let t = t0 + i as i32 as f32 * dt_dx;
            let depth = quad.origin_depth + s * quad.depth_gradient[0] + t * quad.depth_gradient[1];
            let pixel = row + i;
            if !DEPTH || P::depth_passes(depth, out.depth[pixel]) {
                let src = source.color(&cursor);
                if P::keep(src) {
                    if DEPTH && P::WRITES_DEPTH {
                        out.depth[pixel] = depth;
                    }
                    out.color[pixel] = P::compose(src, out.color[pixel])
                }
            }
            source.advance(&mut cursor, 1);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::window;

    #[test]
    fn padded_window_never_drops_an_exactly_covered_sample_on_a_fixed_grid() {
        // Inputs are exact dyadic fractions. Divisions used to find crossings arent usually
        for start in -48..=48 {
            for step in -32..=32 {
                for n in [1, 7, 33, 127] {
                    let (lo, hi) = window(start as f32 / 16., step as f32 / 16., n);
                    for i in 0..n {
                        if (0..=16).contains(&(start + step * i)) {
                            assert!((lo..hi).contains(&i), "start={start}/16 step={step}/16 n={n} i={i}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn near_zero_slopes_saturate_without_losing_visible_samples() {
        for step in [0., -0., f32::MIN_POSITIVE, -f32::MIN_POSITIVE] {
            assert_eq!(window(0.5, step, 64), (0, 64));
            for start in [-1., 2.] {
                let (lo, hi) = window(start, step, 64);
                assert!(lo >= hi);
            }
        }
    }
}

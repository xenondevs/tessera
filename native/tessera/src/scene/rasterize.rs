use super::end_portal::EndPortal;
use super::quad::ScreenQuad;
use super::shade::fixed_factors;
use crate::resource::texture::sprite::Blend;
use image::RgbaImage;
use std::cell::RefCell;
use std::sync::Arc;

/// One texel in fixed-point 32.32 format
const FIXED_ONE: f64 = (1u64 << 32) as f64;

/// The span loop only vectorizes where the texel fetch can become a vec gather
const BRANCHLESS_SPANS: bool = cfg!(any(target_feature = "avx2", target_feature = "sve"));

/// Max size of reained depth buffers in pixels (1024^2)
const RETAINED_DEPTH: usize = 1 << 20;

pub struct Canvas<'a> {
    pub width: u32,
    pub height: u32,
    pub color: &'a mut [u32],
    pub depth: &'a mut [f32],
}

thread_local! {
    static DEPTH_BUFFER: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
}

pub fn render_image(width: u32, height: u32, quads: &mut [ScreenQuad], depth: bool) -> RgbaImage {
    let len = (width * height) as usize;
    if !depth || len > RETAINED_DEPTH {
        let mut depth_buffer = if depth { vec![f32::INFINITY; len] } else { Vec::new() };
        return render_into(width, height, quads, depth, &mut depth_buffer);
    }
    DEPTH_BUFFER.with_borrow_mut(|depth_buffer| {
        depth_buffer.clear();
        depth_buffer.resize(len, f32::INFINITY);
        render_into(width, height, quads, depth, depth_buffer)
    })
}

fn render_into(width: u32, height: u32, quads: &mut [ScreenQuad], depth: bool, depth_buffer: &mut [f32]) -> RgbaImage {
    let len = (width * height) as usize;
    let mut image = RgbaImage::new(width, height);

    // SAFETY: u32 is obviously aligned for u8
    let (before, color, after) = unsafe { image.align_to_mut::<u32>() };
    if before.is_empty() && after.is_empty() {
        render(&mut Canvas { width, height, color, depth: depth_buffer }, quads, depth);
    } else {
        let mut pixels = vec![0u32; len];
        let mut canvas = Canvas { width, height, color: &mut pixels, depth: depth_buffer };
        render(&mut canvas, quads, depth);
        for (bytes, pixel) in image.as_chunks_mut::<4>().0.iter_mut().zip(&pixels) {
            *bytes = pixel.to_ne_bytes();
        }
    }

    image
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PassKind {
    Opaque,
    Cutout(AlphaCutout),
    Translucent,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AlphaCutout {
    /// < 1 is invisible (255)
    Visible,
    /// < 0.5 is invisible (128)
    Half,
    /// < 0.1 is invisible (26)
    Tenth,
}

impl From<Blend> for PassKind {
    fn from(value: Blend) -> Self {
        match value {
            Blend::Opaque => Self::Opaque,
            Blend::Cutout => Self::Cutout(AlphaCutout::Visible),
            Blend::Translucent => Self::Translucent,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum QuadKind {
    Parallelogram,
    Triangle,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Side {
    Front,
    Back,
}

#[derive(Clone, Debug)]
pub enum Shader {
    Sprite,
    EndPortal(Arc<EndPortal>),
}

trait Pass {
    const WRITES_DEPTH: bool;
    /// compose is cheap enough to run on every pixel of a span and select afterwards
    const BRANCHLESS: bool;
    fn depth_passes(depth: f32, stored: f32) -> bool;
    fn keep(src: u32) -> bool;
    fn compose(src: u32, dst: u32) -> u32;
}

struct Opaque;
struct Cutout<const MIN: u32>;
struct Translucent;

impl Pass for Opaque {
    const WRITES_DEPTH: bool = true;
    const BRANCHLESS: bool = true;

    #[inline(always)]
    fn depth_passes(depth: f32, stored: f32) -> bool {
        depth < stored
    }

    #[inline(always)]
    fn keep(_: u32) -> bool {
        true
    }

    #[inline(always)]
    fn compose(src: u32, _: u32) -> u32 {
        src
    }
}

impl<const MIN: u32> Pass for Cutout<MIN> {
    const WRITES_DEPTH: bool = true;
    const BRANCHLESS: bool = true;

    #[inline(always)]
    fn depth_passes(depth: f32, stored: f32) -> bool {
        depth < stored
    }

    #[inline(always)]
    fn keep(src: u32) -> bool {
        src >> 24 >= MIN
    }

    #[inline(always)]
    fn compose(src: u32, _: u32) -> u32 {
        src
    }
}

impl Pass for Translucent {
    const WRITES_DEPTH: bool = false;
    const BRANCHLESS: bool = true;

    // nearer-or-equal for stuff directly drawn on top of each other (e.g. a banner pattern)
    #[inline(always)]
    fn depth_passes(depth: f32, stored: f32) -> bool {
        depth <= stored
    }

    #[inline(always)]
    fn keep(src: u32) -> bool {
        src & 0xFF000000 != 0
    }

    #[inline(always)]
    fn compose(src: u32, dst: u32) -> u32 {
        over(src, dst)
    }
}

trait Coverage {
    fn inside(s: f32, t: f32) -> bool;
}

struct Parallelogram;
struct Triangle;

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

pub(super) trait Source {
    /// Per-row state stepped per pixel
    type Cursor;

    fn cursor(&self, x: i32, y: i32, s: f32, t: f32) -> Self::Cursor;
    fn step(&self, cursor: &mut Self::Cursor);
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
    fn step(&self, cursor: &mut Self::Cursor) {
        cursor[0] += self.per_x[0];
        cursor[1] += self.per_x[1];
    }

    fn color(&self, &[u, v]: &Self::Cursor) -> u32 {
        let x = (u >> 32).clamp(0, self.last[0]) as usize;
        let y = (v >> 32).clamp(0, self.last[1]) as usize;
        (self.texel)(y * self.stride + x)
    }
}

#[inline(always)]
fn modulate<const PREMUL: bool>(texel: u32, k: [u32; 3]) -> u32 {
    let [r, g, b, a] = texel.to_le_bytes();
    let channel = |c: u8, k: u32| {
        let shaded = (c as u32 * k + 0x8000) >> 16;
        if PREMUL {
            let p = shaded * a as u32 + 128;
            ((p + (p >> 8)) >> 8) as u8
        } else {
            shaded as u8
        }
    };
    u32::from_le_bytes([channel(r, k[0]), channel(g, k[1]), channel(b, k[2]), a])
}

/// `RECIPROCAL[a] = floor(2^24 / a) + 1`, exact for `x / a` with `x <= 255 * a + a / 2`
static RECIPROCAL: [u32; 256] = {
    let mut table = [0; 256];
    let mut a = 1;
    while a < 256 {
        table[a] = (1 << 24) / a as u32 + 1;
        a += 1;
    }
    table
};

/// Premultiplied src-over (`src + dst * (1 - src_a)`), two channels per u32 lane
#[inline(always)]
fn over(src: u32, dst: u32) -> u32 {
    const LO: u32 = 0x00FF00FF;
    let inv = 255 - (src >> 24);
    let rb = (dst & LO) * inv + 0x00800080;
    let rb = ((rb + ((rb >> 8) & LO)) >> 8) & LO;
    let ga = ((dst >> 8) & LO) * inv + 0x00800080;
    let ga = (ga + ((ga >> 8) & LO)) & !LO;
    src + (rb | ga)
}

fn unpremultiply(colors: &mut [u32]) {
    let pixel = |p: u32| {
        let [r, g, b, a] = p.to_le_bytes();
        let (a32, reciprocal) = (a as u32, RECIPROCAL[a as usize] as u64);
        let straight = |c: u8| (((c as u32 * 255 + a32 / 2) as u64 * reciprocal) >> 24) as u8;
        u32::from_le_bytes([straight(r), straight(g), straight(b), a])
    };

    let (chunks, rest) = colors.as_chunks_mut::<16>();
    // alpha 0 is all zeros and alpha 255 is already straight
    let skip = |p: &u32| (p >> 24).wrapping_sub(1) >= 254;
    for chunk in chunks {
        if !chunk.iter().all(skip) {
            chunk.iter_mut().for_each(|p| *p = pixel(*p));
        }
    }
    rest.iter_mut().for_each(|p| *p = pixel(*p));
}

#[inline(always)]
fn bbox(quad: &ScreenQuad, width: u32, height: u32) -> (i32, i32, i32, i32) {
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

fn rasterize<P: Pass, C: Coverage, const DEPTH: bool, const PREMUL: bool>(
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
    (min_x, min_y, max_x, max_y): (i32, i32, i32, i32),
    texels: &[T],
    shade: impl Fn(T) -> u32 + Copy,
) {
    let source = TexturedSource::new(quad, |_: usize| 0);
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
        let mut geometry = Span {
            s0,
            t0,
            ds: ds_dx,
            dt: dt_dx,
            depth0: quad.origin_depth,
            depth_s: quad.depth_gradient[0],
            depth_t: quad.depth_gradient[1],
            first: 0,
            cursor: source.cursor(start, y, s0, t0),
            per_x: source.per_x,
            last: source.last,
            stride: source.stride,
        };

        let covered = |i: usize| {
            let (s, t) = geometry.at(i);
            C::inside(s, t)
        };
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
        geometry.first = first;

        let row = (y as u32 * out.width) as usize + start as usize;
        let (from, to) = (row + first, row + end);
        let depths: &mut [f32] = if DEPTH { &mut out.depth[from..to] } else { &mut [] };
        span::<P, DEPTH, T>(&mut out.color[from..to], depths, texels, shade, &geometry);
    }
}

fn fill<P: Pass, C: Coverage, const DEPTH: bool>(
    out: &mut Canvas,
    quad: &ScreenQuad,
    (min_x, min_y, max_x, max_y): (i32, i32, i32, i32),
    source: &impl Source,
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
        let mut cursor = source.cursor(start, y, s0, t0);
        let row_offset = (y as u32 * out.width) as usize;

        let mut i = 0.0f32;
        for x in start..min_x + hi {
            let (s, t) = (s0 + i * ds_dx, t0 + i * dt_dx);
            i += 1.0;
            if C::inside(s, t) {
                let depth = quad.origin_depth + s * quad.depth_gradient[0] + t * quad.depth_gradient[1];
                let pixel = row_offset + x as usize;
                if !DEPTH || P::depth_passes(depth, out.depth[pixel]) {
                    let src = source.color(&cursor);
                    if P::keep(src) {
                        if DEPTH && P::WRITES_DEPTH {
                            out.depth[pixel] = depth;
                        }
                        out.color[pixel] = P::compose(src, out.color[pixel])
                    }
                }
            }
            source.step(&mut cursor);
        }
    }
}

#[inline(never)] // regalloc pressure
fn draw<const PREMUL: bool>(out: &mut Canvas, shaded: &mut Vec<u32>, quad: &ScreenQuad, depth: bool) {
    if let Shader::EndPortal(portal) = &quad.shader {
        let bounds = bbox(quad, out.width, out.height);
        let source = portal.as_source(out);
        return match depth {
            true => fill::<Opaque, Parallelogram, true>(out, quad, bounds, &source),
            false => fill::<Opaque, Parallelogram, false>(out, quad, bounds, &source),
        };
    }
    macro_rules! with_pass {
        ($pass:ty) => {
            match (quad.kind, depth) {
                (QuadKind::Parallelogram, true) => rasterize::<$pass, Parallelogram, true, PREMUL>(out, shaded, quad),
                (QuadKind::Parallelogram, false) => rasterize::<$pass, Parallelogram, false, PREMUL>(out, shaded, quad),
                (QuadKind::Triangle, true) => rasterize::<$pass, Triangle, true, PREMUL>(out, shaded, quad),
                (QuadKind::Triangle, false) => rasterize::<$pass, Triangle, false, PREMUL>(out, shaded, quad),
            }
        };
    }

    match quad.pass {
        PassKind::Opaque => with_pass!(Opaque),
        PassKind::Cutout(AlphaCutout::Visible) => with_pass!(Cutout<1>),
        PassKind::Cutout(AlphaCutout::Tenth) => with_pass!(Cutout<26>),
        PassKind::Cutout(AlphaCutout::Half) => with_pass!(Cutout<128>),
        PassKind::Translucent if PREMUL => with_pass!(Translucent),
        PassKind::Translucent => unreachable!("translucent quad on a straight canvas"),
    }
}

pub(crate) fn render(out: &mut Canvas, quads: &mut [ScreenQuad], depth: bool) {
    let near = |q: &ScreenQuad| {
        let [ds, dt] = q.depth_gradient;
        q.origin_depth
            + match q.kind {
                QuadKind::Parallelogram => ds.min(0.0) + dt.min(0.0),
                QuadKind::Triangle => ds.min(dt).min(0.0),
            }
    };
    let far = |q: &ScreenQuad| {
        let [ds, dt] = q.depth_gradient;
        q.origin_depth
            + match q.kind {
                QuadKind::Parallelogram => ds.max(0.0) + dt.max(0.0),
                QuadKind::Triangle => ds.max(dt).max(0.0),
            }
    };
    let rank = |q: &ScreenQuad| match q.pass {
        PassKind::Opaque => 0,
        PassKind::Cutout(_) => 1,
        PassKind::Translucent => 2,
    };
    let side = |q: &ScreenQuad| !depth && q.side == Side::Front;
    quads.sort_by(|a, b| {
        rank(a).cmp(&rank(b)).then_with(|| match a.pass {
            PassKind::Translucent => far(b).total_cmp(&far(a)).then_with(|| near(a).total_cmp(&near(b))),
            _ => side(a).cmp(&side(b)).then_with(|| near(a).total_cmp(&near(b))),
        })
    });

    let premul = quads.iter().any(|q| q.pass == PassKind::Translucent);
    let mut shaded = Vec::new();
    if premul {
        for quad in quads.iter() {
            draw::<true>(out, &mut shaded, quad, depth);
        }
        unpremultiply(out.color);
    } else {
        for quad in quads.iter() {
            draw::<false>(out, &mut shaded, quad, depth);
        }
    }
}

pub fn needs_depth(part_count: usize, element_count: usize, quads: &[ScreenQuad]) -> bool {
    part_count > 1 || element_count > 1 || quads.iter().any(|q| q.sprite.blend == Blend::Translucent)
}

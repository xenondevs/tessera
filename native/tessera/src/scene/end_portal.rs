use super::rasterize::Canvas;
use super::rasterize::deferred::{DeferredShader, resolve_tagged_spans};
use crate::resource::texture::sprite::Sprite;
use std::sync::Arc;
use ultraviolet::{Mat2, Vec2};

/// [ref](https://github.com/InventivetalentDev/minecraft-assets/blob/26.3/assets/minecraft/shaders/core/rendertype_end_portal.fsh)
const LAYER_TINTS: [[f32; 3]; 16] = [
    [0.022087, 0.098399, 0.110818],
    [0.011892, 0.095924, 0.089485],
    [0.027636, 0.101689, 0.100326],
    [0.046564, 0.109883, 0.114838],
    [0.064901, 0.117696, 0.097189],
    [0.063761, 0.086895, 0.123646],
    [0.084817, 0.111994, 0.166380],
    [0.097489, 0.154120, 0.091064],
    [0.106152, 0.131144, 0.195191],
    [0.097721, 0.110188, 0.187229],
    [0.133516, 0.138278, 0.148582],
    [0.070006, 0.243332, 0.235792],
    [0.196766, 0.142899, 0.214696],
    [0.047281, 0.315338, 0.321970],
    [0.204675, 0.390010, 0.302066],
    [0.080955, 0.314821, 0.661491],
];

const LAYER_TINTS_FIXED: [[u32; 3]; 16] = {
    let mut out = [[0u32; 3]; 16];
    let mut i = 0;
    while i < 16 {
        out[i] = [
            (LAYER_TINTS[i][0] * 65536.0 + 0.5) as u32,
            (LAYER_TINTS[i][1] * 65536.0 + 0.5) as u32,
            (LAYER_TINTS[i][2] * 65536.0 + 0.5) as u32,
        ];
        i += 1;
    }
    out
};

const TILE: usize = 64;
const FIXED_SCALE: f64 = (1u64 << 32) as f64;

#[derive(Copy, Clone, Debug)]
enum Addr {
    Pow2 { shift_x: u32, shift_y: u32, row_shift: u32 },
    General { width: u32, height: u32 },
}

impl Addr {
    fn new(width: u32, height: u32) -> Self {
        if width.is_power_of_two() && height.is_power_of_two() {
            let log_w = width.trailing_zeros();
            let log_h = height.trailing_zeros();
            Self::Pow2 { shift_x: 32 - log_w, shift_y: 32 - log_h, row_shift: log_w }
        } else {
            Self::General { width, height }
        }
    }

    #[inline(always)]
    fn index(self, u: u32, v: u32) -> usize {
        match self {
            Self::Pow2 { shift_x, shift_y, row_shift } => (((v >> shift_y) << row_shift) | (u >> shift_x)) as usize,
            Self::General { width, height } => {
                let x = ((u as u64 * width as u64) >> 32) as usize;
                let y = ((v as u64 * height as u64) >> 32) as usize;
                y * width as usize + x
            }
        }
    }
}

#[derive(Debug)]
enum PortalTexture {
    Gray(Vec<u8>),
    Rgba(Arc<Sprite>),
}

impl PortalTexture {
    fn from_sprite(sprite: Arc<Sprite>) -> Self {
        let pixels = sprite.image.as_raw().as_chunks::<4>().0;
        if pixels.iter().all(|&[r, g, b, _]| r == g && g == b) {
            Self::Gray(pixels.iter().map(|&[r, ..]| r).collect())
        } else {
            Self::Rgba(sprite)
        }
    }
}

#[derive(Debug)]
pub struct EndPortal {
    sky: Arc<Sprite>,
    sky_addr: Addr,
    portal: PortalTexture,
    portal_addr: Addr,
    /// Per layer, `uv = lin * (s, t) + off`
    layers: Vec<(Mat2, Vec2)>,
}

#[inline(always)]
fn to_u32_frac(v: f64) -> u32 {
    (v.rem_euclid(1.0) * FIXED_SCALE) as u64 as u32
}

#[inline(always)]
fn step_u32(delta: f64) -> u32 {
    (delta.rem_euclid(1.0) * FIXED_SCALE).round() as u64 as u32
}

impl EndPortal {
    pub fn new(sky: Arc<Sprite>, portal: Arc<Sprite>, layers: u8, game_time: f32) -> Self {
        let sky_addr = Addr::new(sky.width, sky.height);
        let portal_addr = Addr::new(portal.width, portal.height);
        let portal = PortalTexture::from_sprite(portal);
        let layers = (1..=layers.min(LAYER_TINTS.len() as u8))
            .map(|l| {
                let l = l as f32;
                let theta = ((l * l * 4321.0 + l * 9.0) * 2.0).to_radians();
                let k = (4.5 - l / 4.0) * 2.0;
                let scroll = (2.0 + l / 1.5) * game_time * 1.5;
                let (sin, cos) = theta.sin_cos();
                // counterclockwise, columns
                let rot = Mat2::new(Vec2::new(cos, sin), Vec2::new(-sin, cos));
                (rot * (0.5 * k), Vec2::new(8.5 / l + 0.25, 0.5 * scroll + 0.25))
            })
            .collect();
        Self { sky, sky_addr, portal, portal_addr, layers }
    }

    fn prepare(&self, screen: f64) -> PreparedPortal<'_> {
        let inv = 1.0 / screen;
        let sky_du = step_u32(inv);
        let mut layer_steps = [[0u32; 2]; 16];
        for (slot, (lin, _)) in layer_steps.iter_mut().zip(&self.layers) {
            *slot = [step_u32(lin.cols[0].x as f64 * inv), step_u32(lin.cols[0].y as f64 * inv)];
        }
        PreparedPortal { portal: self, inv_screen: inv, sky_du, layer_steps }
    }
}

impl DeferredShader for EndPortal {
    fn resolve(&self, out: &mut Canvas, tag: u32, bounds: [u32; 4]) {
        let screen = out.width.max(out.height).next_power_of_two().max(512) as f64;
        let prepared = self.prepare(screen);
        resolve_tagged_spans(out, tag, bounds, |span, x, y| prepared.shade_span(span, x, y));
    }
}

struct PreparedPortal<'a> {
    portal: &'a EndPortal,
    inv_screen: f64,
    sky_du: u32,
    layer_steps: [[u32; 2]; 16],
}

impl PreparedPortal<'_> {
    pub(super) fn shade_span(&self, out: &mut [u32], start_x: u32, y: u32) {
        let t = 1.0 - (y as f64 + 0.5) * self.inv_screen;
        let sky_v = to_u32_frac(t);
        let sky_px = self.portal.sky.image.as_raw().as_chunks::<4>().0;
        let sky_addr = self.portal.sky_addr;
        let portal_addr = self.portal.portal_addr;
        let [sky_tr, sky_tg, sky_tb] = LAYER_TINTS_FIXED[0];

        let mut acc_r = [0u32; TILE];
        let mut acc_g = [0u32; TILE];
        let mut acc_b = [0u32; TILE];

        let mut offset = 0usize;
        while offset < out.len() {
            let len = (out.len() - offset).min(TILE);
            let x0 = start_x as usize + offset;
            let s0 = (x0 as f64 + 0.5) * self.inv_screen;

            // Layer 0: colored sky texture
            let mut sky_u = to_u32_frac(s0);
            for i in 0..len {
                // SAFETY: Addr::index is guaranteed < sky.width * sky.height
                let [r, g, b, _] = *unsafe { sky_px.get_unchecked(sky_addr.index(sky_u, sky_v)) };
                acc_r[i] = r as u32 * sky_tr;
                acc_g[i] = g as u32 * sky_tg;
                acc_b[i] = b as u32 * sky_tb;
                sky_u = sky_u.wrapping_add(self.sky_du);
            }

            // Layers 1..=N: outer loop over layers, inner loop over 64-pixel tile
            match &self.portal.portal {
                PortalTexture::Gray(gray) => match portal_addr {
                    Addr::Pow2 { shift_x, shift_y, row_shift } => {
                        for (layer_idx, (lin, off)) in self.portal.layers.iter().enumerate() {
                            let [tr, tg, tb] = LAYER_TINTS_FIXED[layer_idx];
                            let [du, dv] = self.layer_steps[layer_idx];
                            let mut u = to_u32_frac(lin.cols[0].x as f64 * s0 + lin.cols[1].x as f64 * t + off.x as f64);
                            let mut v = to_u32_frac(lin.cols[0].y as f64 * s0 + lin.cols[1].y as f64 * t + off.y as f64);
                            for i in 0..len {
                                let idx = (((v >> shift_y) << row_shift) | (u >> shift_x)) as usize;
                                // SAFETY: shift_x = 32 - log2(w), shift_y = 32 - log2(h) => idx < w * h
                                let g = *unsafe { gray.get_unchecked(idx) } as u32;
                                acc_r[i] += g * tr;
                                acc_g[i] += g * tg;
                                acc_b[i] += g * tb;
                                u = u.wrapping_add(du);
                                v = v.wrapping_add(dv);
                            }
                        }
                    }
                    Addr::General { width, height } => {
                        let (w64, h64, w) = (width as u64, height as u64, width as usize);
                        for (layer_idx, (lin, off)) in self.portal.layers.iter().enumerate() {
                            let [tr, tg, tb] = LAYER_TINTS_FIXED[layer_idx];
                            let [du, dv] = self.layer_steps[layer_idx];
                            let mut u = to_u32_frac(lin.cols[0].x as f64 * s0 + lin.cols[1].x as f64 * t + off.x as f64);
                            let mut v = to_u32_frac(lin.cols[0].y as f64 * s0 + lin.cols[1].y as f64 * t + off.y as f64);
                            for i in 0..len {
                                let tx = ((u as u64 * w64) >> 32) as usize;
                                let ty = ((v as u64 * h64) >> 32) as usize;
                                // SAFETY: tx < width, ty < height => ty * w + tx < w * h
                                let g = *unsafe { gray.get_unchecked(ty * w + tx) } as u32;
                                acc_r[i] += g * tr;
                                acc_g[i] += g * tg;
                                acc_b[i] += g * tb;
                                u = u.wrapping_add(du);
                                v = v.wrapping_add(dv);
                            }
                        }
                    }
                },
                PortalTexture::Rgba(sprite) => {
                    let portal_px = sprite.image.as_raw().as_chunks::<4>().0;
                    for (layer_idx, (lin, off)) in self.portal.layers.iter().enumerate() {
                        let [tr, tg, tb] = LAYER_TINTS_FIXED[layer_idx];
                        let [du, dv] = self.layer_steps[layer_idx];
                        let mut u = to_u32_frac(lin.cols[0].x as f64 * s0 + lin.cols[1].x as f64 * t + off.x as f64);
                        let mut v = to_u32_frac(lin.cols[0].y as f64 * s0 + lin.cols[1].y as f64 * t + off.y as f64);
                        for i in 0..len {
                            // SAFETY: portal_addr.index is guaranteed < sprite.width * sprite.height
                            let [r, g, b, _] = *unsafe { portal_px.get_unchecked(portal_addr.index(u, v)) };
                            acc_r[i] += r as u32 * tr;
                            acc_g[i] += g as u32 * tg;
                            acc_b[i] += b as u32 * tb;
                            u = u.wrapping_add(du);
                            v = v.wrapping_add(dv);
                        }
                    }
                }
            }

            // Finalize tile -> RGBA u32
            let dst = &mut out[offset..offset + len];
            for i in 0..len {
                let r = ((acc_r[i] + 0x8000) >> 16).min(255) as u8;
                let g = ((acc_g[i] + 0x8000) >> 16).min(255) as u8;
                let b = ((acc_b[i] + 0x8000) >> 16).min(255) as u8;
                dst[i] = u32::from_le_bytes([r, g, b, 255]);
            }

            offset += len;
        }
    }
}

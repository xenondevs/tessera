mod blend;
pub(crate) mod deferred;
mod span;

pub use self::blend::{AlphaCutout, PassKind};

use self::blend::{Cutout, Opaque, Translucent, unpremultiply};
use self::deferred::DeferredQueue;
use self::span::{Parallelogram, Triangle, bbox, fill_tag, rasterize};
use super::end_portal::EndPortal;
use super::quad::ScreenQuad;
use crate::resource::texture::sprite::Blend;
use image::RgbaImage;
use std::cell::RefCell;
use std::sync::Arc;

/// Max size of retained depth buffers in pixels (1024^2)
const RETAINED_DEPTH: usize = 1 << 20;

pub struct Canvas<'a> {
    pub width: u32,
    pub height: u32,
    pub color: &'a mut [u32],
    pub depth: &'a mut [f32],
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

thread_local! {
    static DEPTH_BUFFER: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
}

pub fn render_image(width: u32, height: u32, quads: &mut [ScreenQuad], depth: bool) -> RgbaImage {
    let len = (width as usize) * (height as usize);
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
    let len = (width as usize) * (height as usize);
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

#[inline(never)] // regalloc pressure
fn draw<'a, const PREMUL: bool>(
    out: &mut Canvas,
    shaded: &mut Vec<u32>,
    deferred: &mut DeferredQueue<'a>,
    quad: &'a ScreenQuad,
    depth: bool,
) {
    if let Shader::EndPortal(portal) = &quad.shader {
        let bounds @ (min_x, min_y, max_x, max_y) = bbox(quad, out.width, out.height);
        if min_x >= max_x || min_y >= max_y {
            return;
        }
        let tag = deferred.register(&**portal, bounds);
        return match (quad.kind, depth) {
            (QuadKind::Parallelogram, true) => fill_tag::<Parallelogram, true>(out, quad, bounds, tag),
            (QuadKind::Parallelogram, false) => fill_tag::<Parallelogram, false>(out, quad, bounds, tag),
            (QuadKind::Triangle, true) => fill_tag::<Triangle, true>(out, quad, bounds, tag),
            (QuadKind::Triangle, false) => fill_tag::<Triangle, false>(out, quad, bounds, tag),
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
    let mut deferred = DeferredQueue::new();
    if premul {
        let mut resolved = false;
        for quad in quads.iter() {
            if !resolved && quad.pass == PassKind::Translucent {
                deferred.resolve(out);
                resolved = true;
            }
            draw::<true>(out, &mut shaded, &mut deferred, quad, depth);
        }
        if !resolved {
            deferred.resolve(out);
        }
        unpremultiply(out.color);
    } else {
        for quad in quads.iter() {
            draw::<false>(out, &mut shaded, &mut deferred, quad, depth);
        }
        deferred.resolve(out);
    }
}

pub fn needs_depth(part_count: usize, element_count: usize, quads: &[ScreenQuad]) -> bool {
    part_count > 1 || element_count > 1 || quads.iter().any(|q| q.sprite.blend == Blend::Translucent)
}

#[cfg(test)]
mod tests;

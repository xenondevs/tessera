use crate::resource::texture::sprite::Blend;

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

pub(super) trait Pass {
    const WRITES_DEPTH: bool;
    /// compose is cheap enough to run on every pixel of a span and select afterwards
    const BRANCHLESS: bool;
    fn depth_passes(depth: f32, stored: f32) -> bool;
    fn keep(src: u32) -> bool;
    fn compose(src: u32, dst: u32) -> u32;
}

pub(super) struct Opaque;
pub(super) struct Cutout<const MIN: u32>;
pub(super) struct Translucent;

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

#[inline(always)]
pub(super) fn modulate<const PREMUL: bool>(texel: u32, k: [u32; 3]) -> u32 {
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

pub(super) fn unpremultiply(colors: &mut [u32]) {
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

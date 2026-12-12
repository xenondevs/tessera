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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cutout_thresholds_are_inclusive() {
        for alpha in 0..=255 {
            let pixel = (alpha << 24) | 0xffffff;
            assert_eq!(Cutout::<1>::keep(pixel), alpha > 0);
            assert_eq!(Cutout::<26>::keep(pixel), alpha >= 26);
            assert_eq!(Cutout::<128>::keep(pixel), alpha >= 128);
        }
    }

    #[test]
    fn translucent_endpoints_preserve_destination_or_replace_it() {
        let dst = 0xff123456;
        assert_eq!(Translucent::compose(0, dst), dst);
        assert_eq!(Translucent::compose(0xffabcdef, dst), 0xffabcdef);
    }

    #[test]
    fn reciprocal_matches_integer_division_on_its_documented_domain() {
        for a in 1..=255u32 {
            let reciprocal = u64::from(RECIPROCAL[a as usize]);
            for x in 0..=255 * a + a / 2 {
                assert_eq!((u64::from(x) * reciprocal) >> 24, u64::from(x / a), "x={x}, a={a}");
            }
        }
    }

    #[test]
    fn premultiply_matches_rounded_division() {
        for a in 0..=255u8 {
            for c in 0..=255u8 {
                let input = u32::from_le_bytes([c, 255 - c, 255, a]);
                let scale = |v: u8| ((u32::from(v) * u32::from(a) + 127) / 255) as u8;
                let output = modulate::<true>(input, [65536; 3]);
                assert_eq!(output.to_le_bytes(), [scale(c), scale(255 - c), a, a]);
            }
        }
    }

    #[test]
    fn packed_over_matches_independent_channels() {
        for a in 0..=255u8 {
            for b in 0..=255u8 {
                // Use opposite extremes in neighboring lanes to expose unwanted carries.
                for (src, dst) in [
                    ([a, 0, a / 2, a], [0, b, b / 3, b]),
                    ([0, a, a, a], [b, 0, b, b]),
                    ([a, a, a, a], [b, b, b, b]),
                ] {
                    let result = over(u32::from_le_bytes(src), u32::from_le_bytes(dst)).to_le_bytes();
                    let expected = std::array::from_fn(|i| src[i] + ((u32::from(dst[i]) * u32::from(255 - a) + 127) / 255) as u8);
                    assert_eq!(result, expected, "src={src:?}, dst={dst:?}");
                    assert!(result[..3].iter().all(|&v| v <= result[3]));
                }
            }
        }
    }

    #[test]
    fn unpremultiply_handles_every_valid_channel_and_chunk_boundary() {
        for a in 0..=255u8 {
            let mut pixels: Vec<_> = (0..=a).map(|c| u32::from_le_bytes([c, a - c, a, a])).collect();
            unpremultiply(&mut pixels);
            for (c, pixel) in (0..=a).zip(pixels) {
                let scale = |v: u8| {
                    if a == 0 {
                        0
                    } else {
                        ((u32::from(v) * 255 + u32::from(a) / 2) / u32::from(a)) as u8
                    }
                };
                assert_eq!(pixel.to_le_bytes(), [scale(c), scale(a - c), scale(a), a]);
            }
        }
        let mut endpoints = [0, 0xff123456].repeat(17);
        let original = endpoints.clone();
        unpremultiply(&mut endpoints);
        assert_eq!(endpoints, original);
    }
}

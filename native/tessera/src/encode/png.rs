use super::{Bounds, find_bounds_with_palette, palletize};
use image::RgbaImage;
use png::{BitDepth, ColorType, Compression, Encoder, Filter};

pub fn encode(image: &RgbaImage) -> Vec<u8> {
    match palletize(image) {
        Some((palette, indices)) => encode_indexed(image.width(), image.height(), palette, indices),
        None => encode_rgba(image),
    }
}

pub fn encode_with_bounds(image: &RgbaImage) -> (Vec<u8>, Option<Bounds>) {
    match palletize(image) {
        Some((palette, indices)) => {
            let bounds = find_bounds_with_palette(image, Some((&palette, &indices)));
            let png = encode_indexed(image.width(), image.height(), palette, indices);
            (png, bounds)
        }
        None => (encode_rgba(image), find_bounds_with_palette(image, None)),
    }
}

fn encode_indexed(width: u32, height: u32, mut palette: Vec<[u8; 4]>, mut indices: Vec<u8>) -> Vec<u8> {
    // sort so non-opaque colors come first
    let translucent = palette.iter().filter(|color| color[3] != 255).count();
    if !palette[..translucent].iter().all(|color| color[3] != 255) {
        let mut remap = [0u8; 256];
        let mut sorted = Vec::with_capacity(palette.len());
        for tr_pass in [true, false] {
            for (idx, color) in palette.iter().enumerate() {
                if (color[3] != 255) == tr_pass {
                    remap[idx] = sorted.len() as u8;
                    sorted.push(*color);
                }
            }
        }
        palette = sorted;
        indices.iter_mut().for_each(|idx| *idx = remap[usize::from(*idx)])
    }

    let mut out = Vec::with_capacity(indices.len() / 2);
    let mut encoder = Encoder::new(&mut out, width, height);
    encoder.set_color(ColorType::Indexed);
    encoder.set_depth(BitDepth::Eight);
    encoder.set_palette(
        palette
            .iter()
            .flat_map(|color| [color[0], color[1], color[2]])
            .collect::<Vec<u8>>(),
    );
    if translucent > 0 {
        encoder.set_trns(palette[..translucent].iter().map(|color| color[3]).collect::<Vec<u8>>());
    }
    encoder.set_compression(Compression::Fast);
    encoder.set_filter(Filter::Adaptive);

    let mut writer = encoder.write_header().expect("the header matches the data");
    writer.write_image_data(&indices).expect("writing to a vec cant fail");
    writer.finish().expect("writing to a vec cant fail");
    out
}

fn encode_rgba(image: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::with_capacity(image.as_raw().len() / 4);
    let mut encoder = Encoder::new(&mut out, image.width(), image.height());
    encoder.set_color(ColorType::Rgba);
    encoder.set_depth(BitDepth::Eight);
    encoder.set_compression(Compression::Fast);
    let mut writer = encoder.write_header().expect("the header matches the data");
    writer
        .write_image_data(image.as_raw())
        .expect("writing to a vec cant fail");
    writer.finish().expect("writing to a vec cant fail");
    out
}

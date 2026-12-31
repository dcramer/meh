use gpui_kit::Image;
use image::{DynamicImage, ImageFormat, ImageResult};
#[cfg(any(windows, test))]
use image::{Rgb, RgbImage};
use std::io::Cursor;

pub fn decode(image: &Image) -> ImageResult<DynamicImage> {
    image::load_from_memory(&image.bytes)
}

pub fn png(pixels: &DynamicImage) -> ImageResult<Vec<u8>> {
    let mut png = Cursor::new(vec![]);
    pixels.write_to(&mut png, ImageFormat::Png)?;
    Ok(png.into_inner())
}

#[cfg(any(windows, test))]
pub fn dib(pixels: DynamicImage) -> Vec<u8> {
    const HEADER_SIZE: u32 = 40;
    const PLANES: u32 = 1;
    const BITS_PER_PIXEL: u32 = 24;
    const UNCOMPRESSED_WITH_DEFAULTS: [u32; 6] = [0; 6];
    let pixels = on_white(pixels);
    let (width, height) = pixels.dimensions();
    let format = PLANES | BITS_PER_PIXEL << 16;
    let header = [HEADER_SIZE, width, height, format].into_iter();
    let header = header.chain(UNCOMPRESSED_WITH_DEFAULTS);
    let mut dib: Vec<u8> = header.flat_map(u32::to_le_bytes).collect();
    for row in pixels.rows().rev() {
        dib.extend(row.flat_map(|&Rgb([red, green, blue])| [blue, green, red]));
        dib.resize(dib.len().next_multiple_of(4), 0);
    }
    dib
}

#[cfg(any(windows, test))]
fn on_white(pixels: DynamicImage) -> RgbImage {
    if !pixels.color().has_alpha() {
        return pixels.into_rgb8();
    }
    let pixels = pixels.into_rgba8();
    RgbImage::from_fn(pixels.width(), pixels.height(), |x, y| {
        let [red, green, blue, alpha] = pixels.get_pixel(x, y).0.map(u16::from);
        let blend = |color: u16| ((color * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
        Rgb([blend(red), blend(green), blend(blue)])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};
    use std::prelude::v1::test;

    #[test]
    fn a_webp_becomes_a_png_with_the_same_pixels() {
        let pixels = RgbaImage::from_pixel(3, 2, Rgba([10, 20, 30, 128]));
        let mut webp = Cursor::new(vec![]);
        pixels.write_to(&mut webp, ImageFormat::WebP).unwrap();
        let webp = Image::from_bytes(gpui_kit::ImageFormat::Webp, webp.into_inner());
        let made = png(&decode(&webp).unwrap()).unwrap();
        let made = image::load_from_memory_with_format(&made, ImageFormat::Png);
        assert_eq!(made.unwrap().into_rgba8(), pixels);
    }

    #[test]
    fn a_bitmap_has_no_file_header_and_white_where_it_was_transparent() {
        let mut pixels = RgbaImage::from_pixel(1, 2, Rgba([10, 20, 30, 255]));
        pixels.put_pixel(0, 1, Rgba([0, 0, 0, 0]));
        let made = dib(pixels.into());
        let number = |at: usize| u32::from_le_bytes(made[at..at + 4].try_into().unwrap());
        let (header, width, height, compression) = (number(0), number(4), number(8), number(16));
        assert_eq!((header, width, height, compression), (40, 1, 2, 0));
        assert_eq!(made[14], 24, "bits for each pixel");
        assert_eq!(made[40..], [255, 255, 255, 0, 30, 20, 10, 0]);
    }
}

use image::{
    DynamicImage, ExtendedColorType, ImageEncoder as _, ImageFormat, ImageReader, Limits, Rgba,
    RgbaImage,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use meh_link::{
    icons::{Icon, sum_of},
    pairing::Bytes,
};
use serde::{Deserialize, Serialize};
use std::io::Cursor;

const SMALLEST: u32 = 16;
const LARGEST: u32 = 1024;
const MOST_MEMORY: u64 = 16 * 1024 * 1024;
const DRAWN: u32 = 64;
const DRAWN_SMALLER: u32 = 48;
const MOST_DRAWN_BYTES: usize = 11 * 1024;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const ICO: &[u8] = &[0, 0, 1, 0];
const ICO_HEADER: usize = 6;
const ICO_ENTRY: usize = 16;

const DARK_PANEL: [f32; 3] = [30.0, 31.0, 34.0];
const LIGHT_PANEL: [f32; 3] = [248.0, 247.0, 245.0];
const SEEN: u8 = 32;
const STANDS_OUT: f32 = 1.5;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drawn {
    pub png: Bytes,
    pub icon: Icon,
}

pub struct Found {
    pub side: u32,
    pub drawn: Drawn,
}

pub fn draw(bytes: &[u8]) -> Option<Found> {
    let picture = read(bytes)?;
    let side = picture.width().max(picture.height());
    if is_blank(&picture) {
        return None;
    }
    let sizes = [DRAWN, DRAWN_SMALLER].into_iter();
    let mut drawn = sizes.map(|size| shrunk(&picture, side.min(size)));
    let (small, png) = drawn.find_map(|small| {
        let png = encoded(&small).filter(|png| png.len() <= MOST_DRAWN_BYTES)?;
        Some((small, png))
    })?;
    let icon = Icon {
        sum: sum_of(&png),
        fades_on_dark: fades_on(DARK_PANEL, &small),
        fades_on_light: fades_on(LIGHT_PANEL, &small),
    };
    let png = Bytes(png);
    let drawn = Drawn { png, icon };
    Some(Found { side, drawn })
}

fn read(bytes: &[u8]) -> Option<RgbaImage> {
    if bytes.starts_with(ICO) {
        let (header, picture) = largest_in(bytes)?;
        if picture.starts_with(PNG) {
            return decoded(picture, ImageFormat::Png);
        }
        return decoded(&[&header, picture].concat(), ImageFormat::Ico);
    }
    let format = match bytes {
        _ if bytes.starts_with(PNG) => ImageFormat::Png,
        [0xFF, 0xD8, 0xFF, ..] => ImageFormat::Jpeg,
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => ImageFormat::WebP,
        _ => return None,
    };
    decoded(bytes, format)
}

fn largest_in(ico: &[u8]) -> Option<([u8; ICO_HEADER + ICO_ENTRY], &[u8])> {
    let count = u16::from_le_bytes([*ico.get(4)?, *ico.get(5)?]);
    let (entries, _) = ico[ICO_HEADER..].as_chunks::<ICO_ENTRY>();
    let of = |entry: &[u8; ICO_ENTRY]| {
        let number = |at: usize| u32::from_le_bytes(entry[at..at + 4].try_into().unwrap()) as usize;
        let (length, start) = (number(8), number(12));
        let picture = ico.get(start..start.checked_add(length)?)?;
        let side = |at: usize| match entry[at] {
            0 => 256,
            side => u32::from(side),
        };
        let depth = u16::from_le_bytes([entry[6], entry[7]]);
        let mut alone = [0; ICO_HEADER + ICO_ENTRY];
        alone[..ICO_HEADER].copy_from_slice(&[0, 0, 1, 0, 1, 0]);
        alone[ICO_HEADER..].copy_from_slice(entry);
        alone[ICO_HEADER + 12..].copy_from_slice(&((ICO_HEADER + ICO_ENTRY) as u32).to_le_bytes());
        Some(((side(0) * side(1), depth), (alone, picture)))
    };
    let all = entries.iter().take(usize::from(count)).filter_map(of);
    all.max_by_key(|(size, _)| *size).map(|(_, found)| found)
}

fn decoded(bytes: &[u8], format: ImageFormat) -> Option<RgbaImage> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(LARGEST);
    limits.max_image_height = Some(LARGEST);
    limits.max_alloc = Some(MOST_MEMORY);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    let decoder = reader.into_decoder().ok()?;
    let (width, height) = image::ImageDecoder::dimensions(&decoder);
    let (short, long) = (width.min(height), width.max(height));
    if short < SMALLEST || long > short * 2 {
        return None;
    }
    DynamicImage::from_decoder(decoder)
        .ok()
        .map(DynamicImage::into_rgba8)
}

fn is_blank(picture: &RgbaImage) -> bool {
    let pixels = u64::from(picture.width()) * u64::from(picture.height());
    let seen = picture.pixels().filter(|pixel| pixel[3] >= SEEN).count() as u64;
    if seen * 50 < pixels {
        return true;
    }
    let first = *picture.get_pixel(0, 0);
    let is_like_it = |pixel: &Rgba<u8>| {
        let both = pixel.0.iter().zip(first.0);
        both.into_iter()
            .all(|(one, other)| one.abs_diff(other) <= 8)
    };
    picture.pixels().all(is_like_it)
}

fn shrunk(picture: &RgbaImage, side: u32) -> RgbaImage {
    let (width, height) = picture.dimensions();
    let long = width.max(height);
    let fit = |length: u32| (length * side / long).max(1);
    let (wide, tall) = (fit(width), fit(height));
    let mut small = RgbaImage::new(side, side);
    let (left, top) = ((side - wide) / 2, (side - tall) / 2);
    for y in 0..tall {
        for x in 0..wide {
            let pixel = averaged(picture, part(x, wide, width), part(y, tall, height));
            small.put_pixel(left + x, top + y, pixel);
        }
    }
    small
}

fn part(at: u32, of: u32, length: u32) -> (f32, f32) {
    let each = length as f32 / of as f32;
    (at as f32 * each, (at + 1) as f32 * each)
}

fn averaged(picture: &RgbaImage, across: (f32, f32), down: (f32, f32)) -> Rgba<u8> {
    let (mut sum, mut opacity, mut area) = ([0.0; 3], 0.0, 0.0);
    for (y, height) in covered(down, picture.height()) {
        for (x, width) in covered(across, picture.width()) {
            let share = width * height;
            let [colour @ .., alpha] = picture.get_pixel(x, y).0;
            let weight = share * f32::from(alpha);
            for (sum, part) in sum.iter_mut().zip(colour) {
                *sum += weight * f32::from(part);
            }
            opacity += weight;
            area += share;
        }
    }
    if opacity <= 0.0 {
        return Rgba([0; 4]);
    }
    let [red, green, blue] = sum.map(|part| (part / opacity).round() as u8);
    Rgba([red, green, blue, (opacity / area).round() as u8])
}

fn covered((from, to): (f32, f32), length: u32) -> impl Iterator<Item = (u32, f32)> {
    let last = (to.ceil() as u32).min(length);
    (from as u32..last).filter_map(move |at| {
        let share = to.min((at + 1) as f32) - from.max(at as f32);
        (share > 0.001).then_some((at, share))
    })
}

fn encoded(picture: &RgbaImage) -> Option<Vec<u8>> {
    let mut png = vec![];
    let (width, height) = picture.dimensions();
    PngEncoder::new_with_quality(&mut png, CompressionType::Best, FilterType::Adaptive)
        .write_image(picture, width, height, ExtendedColorType::Rgba8)
        .ok()?;
    Some(png)
}

fn fades_on(panel: [f32; 3], picture: &RgbaImage) -> bool {
    let behind = brightness(panel);
    let seen = picture.pixels().filter(|pixel| pixel[3] >= SEEN);
    let (mut all, mut clear) = (0, 0);
    for pixel in seen {
        let alpha = f32::from(pixel[3]) / 255.0;
        let on_it = |at: usize| f32::from(pixel[at]) * alpha + panel[at] * (1.0 - alpha);
        let its = brightness([on_it(0), on_it(1), on_it(2)]);
        let contrast = (its.max(behind) + 0.05) / (its.min(behind) + 0.05);
        all += 1;
        clear += u32::from(contrast >= STANDS_OUT);
    }
    clear * 10 < all
}

fn brightness(colour: [f32; 3]) -> f32 {
    let [red, green, blue] = colour.map(|part| match part / 255.0 {
        dim if dim <= 0.04045 => dim / 12.92,
        part => ((part + 0.055) / 1.055).powf(2.4),
    });
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

#[cfg(test)]
mod tests;

use super::shrinks::{Colours, Shrinks, Small};
use crate::media::CantMake;
use image::{
    ColorType, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, metadata::Orientation,
};
use meh_proto::content::Size;
use png::{BitDepth, Transformations};
use std::io::Cursor;

const MEGAPIXEL: u64 = 1_000_000;
const MOST_MEGAPIXELS: u64 = 100;
const LONGEST_SIDE: u32 = u16::MAX as u32;
const MB: u64 = 1024 * 1024;
const MOST_MEMORY: u64 = 150 * MB;
const LARGEST_PROFILE: usize = 32 * 1024;
const COEFFICIENTS: u64 = 2;

pub struct Opened {
    pub small: Small,
    pub profile: Option<Vec<u8>>,
}

pub fn open(bytes: &[u8], fits: impl Fn(Size) -> Size) -> Result<Opened, CantMake> {
    let format = image::guess_format(bytes).map_err(|_| CantMake::Unknown)?;
    if format == ImageFormat::Png
        && let Some(opened) = by_rows(bytes, &fits)?
    {
        return Ok(opened);
    }
    whole(bytes, format, fits)
}

fn by_rows(bytes: &[u8], fits: impl Fn(Size) -> Size) -> Result<Option<Opened>, CantMake> {
    let limits = png::Limits {
        bytes: MOST_MEMORY as usize,
    };
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(bytes), limits);
    decoder.set_ignore_text_chunk(true);
    decoder.set_transformations(Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let info = reader.info();
    if info.interlaced {
        return Ok(None);
    }
    let size = Size {
        width: info.width,
        height: info.height,
    };
    has_few_pixels(size)?;
    let profile = info.icc_profile.as_deref().and_then(kept);
    let (colour, depth) = reader.output_color_type();
    if depth != BitDepth::Eight {
        return Ok(None);
    }
    let mut shrinks = Shrinks::new(size, fits(size), Colours::of(colour.samples()));
    while let Some(row) = reader.next_row()? {
        shrinks.row(row.data());
    }
    Ok(Some(Opened {
        small: shrinks.done(),
        profile,
    }))
}

fn whole(
    bytes: &[u8],
    format: ImageFormat,
    fits: impl Fn(Size) -> Size,
) -> Result<Opened, CantMake> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(MOST_MEMORY);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    let size = Size { width, height };
    has_few_pixels(size)?;
    let held = match format == ImageFormat::Jpeg && is_progressive(bytes) {
        true => decoder.total_bytes() * COEFFICIENTS,
        false => 0,
    };
    let takes = decoder.total_bytes() + held;
    if takes > MOST_MEMORY {
        return Err(CantMake::TooMuchMemory(takes / MB));
    }
    let turned = match format {
        ImageFormat::Png => Orientation::NoTransforms,
        _ => decoder.orientation()?,
    };
    let profile = decoder.icc_profile()?.as_deref().and_then(kept);
    let image = DynamicImage::from_decoder(decoder)?;
    let image = match image.color() {
        ColorType::L8 | ColorType::La8 | ColorType::Rgb8 | ColorType::Rgba8 => image,
        colour if colour.has_alpha() => image.into_rgba8().into(),
        _ => image.into_rgb8().into(),
    };
    let channels = usize::from(image.color().channel_count());
    let mut shrinks = Shrinks::new(size, fits(size), Colours::of(channels));
    image
        .as_bytes()
        .chunks_exact(width as usize * channels)
        .for_each(|row| shrinks.row(row));
    Ok(Opened {
        small: shrinks.done().turned(turned),
        profile,
    })
}

fn has_few_pixels(Size { width, height }: Size) -> Result<(), CantMake> {
    let longest = width.max(height);
    if longest > LONGEST_SIDE {
        return Err(CantMake::TooLong(longest));
    }
    let pixels = u64::from(width) * u64::from(height);
    match pixels <= MOST_MEGAPIXELS * MEGAPIXEL {
        true => Ok(()),
        false => Err(CantMake::TooManyPixels(pixels / MEGAPIXEL)),
    }
}

fn kept(profile: &[u8]) -> Option<Vec<u8>> {
    let is_rgb = profile.get(16..20) == Some(b"RGB ");
    (is_rgb && profile.len() <= LARGEST_PROFILE).then(|| profile.to_vec())
}

fn is_progressive(jpeg: &[u8]) -> bool {
    let mut at = 2;
    while let Some([0xFF, marker, high, low]) = jpeg.get(at..at + 4) {
        match marker {
            0xFF => at += 1,
            0xC2 => return true,
            0xDA => return false,
            _ => at += 2 + usize::from(u16::from_be_bytes([*high, *low])),
        }
    }
    false
}

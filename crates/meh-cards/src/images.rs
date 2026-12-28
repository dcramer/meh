pub mod decode;
pub mod resize;

use super::{CantMake, Made, Preview};
use base64::{Engine as _, engine::general_purpose::STANDARD_NO_PAD};
use decode::DecodedImage;
use image::{
    ExtendedColorType, ImageEncoder, ImageFormat,
    codecs::{jpeg::JpegEncoder, png::PngEncoder},
};
use meh_proto::{cards::plain, content::Size};
use resize::RgbaBuffer;

const ACROSS: u32 = 640;
const SHORT_SIDE: u32 = 240;
const LONGEST: u32 = 4096;
const LARGEST: usize = 200 * 1024;
const OWN_ACROSS: u32 = 960;
const OWN_BYTES: usize = 100 * 1024;
const DRAWING: &str = "image/svg+xml";
const DRAWING_BYTES: usize = 1024 * 1024;
const BLUR_ACROSS: u32 = 100;
const QUALITIES: [u8; 2] = [80, 60];
const SMALLER: f64 = 0.7;

const SHOWN: [ImageFormat; 4] = [
    ImageFormat::Png,
    ImageFormat::Jpeg,
    ImageFormat::WebP,
    ImageFormat::Gif,
];

pub fn detect_image_mime(bytes: &[u8]) -> Option<&'static str> {
    let format = image::guess_format(bytes).ok()?;
    SHOWN.contains(&format).then(|| format.to_mime_type())
}

pub fn make(mime: &str, bytes: &[u8]) -> Result<Made, CantMake> {
    if plain(mime) == DRAWING {
        return match bytes.len() <= DRAWING_BYTES {
            true => Ok(Made {
                blur: None,
                preview: Preview::Itself,
            }),
            false => Err(CantMake::Unknown),
        };
    }
    let DecodedImage { small, profile } = decode::decode(bytes, fits)?;
    let is_its_own = bytes.len() <= OWN_BYTES
        && Size::of_image(bytes).is_some_and(|size| size.width.max(size.height) <= OWN_ACROSS);
    if is_its_own {
        return Ok(Made {
            blur: Some(blur_of(&small)),
            preview: Preview::Itself,
        });
    }
    made_of(small, profile.as_deref())
}

pub fn made_of(small: RgbaBuffer, profile: Option<&[u8]>) -> Result<Made, CantMake> {
    Ok(Made {
        blur: Some(blur_of(&small)),
        preview: written(small, profile)?,
    })
}

fn fits(size: Size) -> Size {
    let (long, short) = (size.width.max(size.height), size.width.min(size.height));
    let [long, short] = [long, short].map(f64::from);
    let whole = f64::from(ACROSS) / long;
    let readable = (f64::from(SHORT_SIDE) / short).min(f64::from(LONGEST) / long);
    scaled(size, whole.max(readable).min(1.))
}

fn scaled(size: Size, by: f64) -> Size {
    let side = |side: u32| ((f64::from(side) * by).round() as u32).max(1);
    Size {
        width: side(size.width),
        height: side(size.height),
    }
}

fn blur_of(small: &RgbaBuffer) -> String {
    let longest = small.size.width.max(small.size.height);
    let by = (f64::from(BLUR_ACROSS) / f64::from(longest)).min(1.);
    let tiny = small.shrunk(scaled(small.size, by));
    let (width, height) = (tiny.size.width as usize, tiny.size.height as usize);
    STANDARD_NO_PAD.encode(thumbhash::rgba_to_thumb_hash(width, height, &tiny.rgba))
}

fn written(mut small: RgbaBuffer, profile: Option<&[u8]>) -> Result<Preview, CantMake> {
    loop {
        let (mime, bytes) = match small.is_see_through() {
            true => ("image/png", as_png(&small, profile)?),
            false => ("image/jpeg", as_jpeg(&small, profile)?),
        };
        if bytes.len() <= LARGEST {
            return Ok(Preview::Smaller {
                mime: mime.to_owned(),
                bytes,
            });
        }
        small = small.shrunk(scaled(small.size, SMALLER));
    }
}

fn as_png(small: &RgbaBuffer, profile: Option<&[u8]>) -> Result<Vec<u8>, CantMake> {
    let mut bytes = vec![];
    let encoder = PngEncoder::new(&mut bytes);
    write(
        encoder,
        small,
        &small.rgba,
        ExtendedColorType::Rgba8,
        profile,
    )?;
    Ok(bytes)
}

fn as_jpeg(small: &RgbaBuffer, profile: Option<&[u8]>) -> Result<Vec<u8>, CantMake> {
    let mut bytes = vec![];
    for quality in QUALITIES {
        bytes = jpeg(small, quality, profile)?;
        if bytes.len() <= LARGEST {
            break;
        }
    }
    Ok(bytes)
}

pub fn jpeg(small: &RgbaBuffer, quality: u8, profile: Option<&[u8]>) -> Result<Vec<u8>, CantMake> {
    let (pixels, _) = small.rgba.as_chunks::<4>();
    let rgb: Vec<u8> = pixels
        .iter()
        .flat_map(|[r, g, b, _]| [*r, *g, *b])
        .collect();
    let mut bytes = vec![];
    let encoder = JpegEncoder::new_with_quality(&mut bytes, quality);
    write(encoder, small, &rgb, ExtendedColorType::Rgb8, profile)?;
    Ok(bytes)
}

fn write(
    mut encoder: impl ImageEncoder,
    small: &RgbaBuffer,
    pixels: &[u8],
    colour: ExtendedColorType,
    profile: Option<&[u8]>,
) -> image::ImageResult<()> {
    if let Some(profile) = profile {
        encoder
            .set_icc_profile(profile.to_vec())
            .map_err(image::ImageError::Unsupported)?;
    }
    encoder.write_image(pixels, small.size.width, small.size.height, colour)
}

#[cfg(test)]
pub mod tests;

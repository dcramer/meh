use image::{
    DynamicImage, ExtendedColorType, ImageEncoder as _, ImageFormat, ImageReader, Limits, Rgba,
    RgbaImage,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use meh_link::{
    icons::{Icon, sum_of},
    pairing::Bytes,
};
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{Group, ImageHrefResolver, Node, Options, Paint, Tree},
};
use serde::{Deserialize, Serialize};
use std::io::Cursor;

const SMALLEST: u32 = 16;
const LARGEST: u32 = 1024;
const LARGEST_UPLOAD_SIDE: u32 = 2048;
const MOST_MEMORY: u64 = 16 * 1024 * 1024;
const MOST_UPLOAD_MEMORY: u64 = 24 * 1024 * 1024;
const DRAWN: u32 = 64;
const DRAWN_SMALLER: u32 = 48;
pub const MOST_DRAWN_BYTES: usize = 11 * 1024;
pub const LARGEST_UPLOAD: usize = 1024 * 1024;
pub const LARGEST_SVG: usize = 256 * 1024;
const MOST_SVG_NODES: usize = 2_000;
const MOST_SVG_SEGMENTS: usize = 20_000;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const ICO: &[u8] = &[0, 0, 1, 0];
const ICO_HEADER: usize = 6;
const ICO_ENTRY: usize = 16;

const DARK_PANEL: [f32; 3] = [30.0, 31.0, 34.0];
const LIGHT_PANEL: [f32; 3] = [248.0, 247.0, 245.0];
const SEEN: u8 = 32;
const OPAQUE: u8 = 240;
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

pub fn draw_raster(bytes: &[u8]) -> Option<Found> {
    let picture = read_raster(bytes, LARGEST, MOST_MEMORY).ok()?;
    finish(picture).ok()
}

pub fn draw_png_only(bytes: &[u8]) -> Option<Found> {
    if bytes.len() > MOST_DRAWN_BYTES || !bytes.starts_with(PNG) {
        return None;
    }
    let picture = decoded(bytes, ImageFormat::Png, DRAWN, MOST_MEMORY).ok()?;
    finish(picture).ok()
}

pub fn draw_upload(bytes: &[u8]) -> Result<Found, String> {
    if bytes.is_empty() {
        return Err("that file is empty".to_owned());
    }
    if bytes.len() > LARGEST_UPLOAD {
        return Err("that image is too large (1 MB max)".to_owned());
    }
    let picture = match read_raster(bytes, LARGEST_UPLOAD_SIDE, MOST_UPLOAD_MEMORY) {
        Ok(picture) => picture,
        Err(why) if looks_like_svg(bytes) => {
            read_svg(bytes).map_err(|svg_why| if svg_why.is_empty() { why } else { svg_why })?
        }
        Err(why) => return Err(why),
    };
    finish(picture)
}

fn finish(picture: RgbaImage) -> Result<Found, String> {
    let side = picture.width().max(picture.height());
    if is_blank(&picture) {
        return Err("that image looks blank".to_owned());
    }
    let sizes = [DRAWN, DRAWN_SMALLER].into_iter();
    let mut drawn = sizes.map(|size| shrunk(&picture, side.min(size)));
    let Some((small, png)) = drawn.find_map(|small| {
        let png = encoded(&small).filter(|png| png.len() <= MOST_DRAWN_BYTES)?;
        Some((small, png))
    }) else {
        return Err("that image couldn't be encoded".to_owned());
    };
    let icon = Icon {
        sum: sum_of(&png),
        fades_on_dark: fades_on(DARK_PANEL, &small),
        fades_on_light: fades_on(LIGHT_PANEL, &small),
    };
    let png = Bytes(png);
    let drawn = Drawn { png, icon };
    Ok(Found { side, drawn })
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let Ok(text) = str::from_utf8(bytes) else {
        return false;
    };
    first_xml_tag(text).is_some_and(|tag| tag == "svg")
}

fn first_xml_tag(text: &str) -> Option<String> {
    let mut rest = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("<!--") {
            let end = after.find("-->")?;
            rest = &after[end + 3..];
        } else if let Some(after) = rest.strip_prefix("<?") {
            let end = after.find("?>")?;
            rest = &after[end + 2..];
        } else if rest.starts_with("<!") {
            rest = skip_xml_declaration(rest)?;
        } else {
            let after = rest.strip_prefix('<')?;
            if after.starts_with('/') {
                return None;
            }
            let name = xml_tag_name(after)?;
            return Some(xml_local_name(name));
        }
    }
}

fn check_svg_xml(text: &str) -> Result<(), String> {
    let mut rest = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut root_seen = false;
    while let Some(open) = rest.find('<') {
        rest = &rest[open..];
        if let Some(after) = rest.strip_prefix("<!--") {
            let Some(end) = after.find("-->") else {
                return Err("that SVG couldn't be read".to_owned());
            };
            rest = &after[end + 3..];
        } else if let Some(after) = rest.strip_prefix("<![CDATA[") {
            let Some(end) = after.find("]]>") else {
                return Err("that SVG couldn't be read".to_owned());
            };
            rest = &after[end + 3..];
        } else if let Some(after) = rest.strip_prefix("<?") {
            let Some(end) = after.find("?>") else {
                return Err("that SVG couldn't be read".to_owned());
            };
            rest = &after[end + 2..];
        } else if rest.starts_with("<!") {
            let Some(next) = skip_xml_declaration(rest) else {
                return Err("that SVG couldn't be read".to_owned());
            };
            let decl = &rest[..rest.len() - next.len()];
            if decl.to_ascii_lowercase().contains("<!entity") {
                return Err("that SVG uses entities meh doesn't allow in icons".to_owned());
            }
            rest = next;
        } else if let Some(after) = rest.strip_prefix("</") {
            let Some(end) = after.find('>') else {
                return Err("that SVG couldn't be read".to_owned());
            };
            rest = &after[end + 1..];
        } else {
            let after = &rest[1..];
            let Some(name) = xml_tag_name(after) else {
                return Err("that SVG couldn't be read".to_owned());
            };
            let local = xml_local_name(name);
            if !root_seen {
                root_seen = true;
                if local != "svg" {
                    return Err("that SVG couldn't be read".to_owned());
                }
            }
            match local.as_str() {
                "image" => {
                    return Err("that SVG embeds an image meh doesn't allow in icons".to_owned());
                }
                "text" | "tspan" | "textpath" => {
                    return Err("that SVG uses text meh can't draw in icons".to_owned());
                }
                "foreignobject" => {
                    return Err("that SVG embeds content meh doesn't allow in icons".to_owned());
                }
                "filter" | "mask" | "pattern" => {
                    return Err("that SVG uses effects meh doesn't allow in icons".to_owned());
                }
                "script" => {
                    return Err("that SVG uses scripts meh doesn't allow in icons".to_owned());
                }
                _ => {}
            }
            let Some(next) = skip_xml_tag(&after[name.len()..]) else {
                return Err("that SVG couldn't be read".to_owned());
            };
            rest = next;
        }
    }
    if !root_seen {
        return Err("that SVG couldn't be read".to_owned());
    }
    Ok(())
}

fn xml_tag_name(after_lt: &str) -> Option<&str> {
    let end = after_lt
        .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
        .unwrap_or(after_lt.len());
    let name = &after_lt[..end];
    (!name.is_empty()).then_some(name)
}

fn xml_local_name(name: &str) -> String {
    name.rsplit_once(':')
        .map_or(name, |(_, local)| local)
        .to_ascii_lowercase()
}

fn skip_xml_tag(rest: &str) -> Option<&str> {
    let mut quote: Option<u8> = None;
    for (idx, byte) in rest.bytes().enumerate() {
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None if byte == b'>' => return Some(&rest[idx + 1..]),
            None => {}
        }
    }
    None
}

fn skip_xml_declaration(rest: &str) -> Option<&str> {
    let mut quote: Option<u8> = None;
    let mut bracket_depth: usize = 0;
    for (idx, byte) in rest.bytes().enumerate().skip(2) {
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None if byte == b'[' => bracket_depth += 1,
            None if byte == b']' && bracket_depth > 0 => bracket_depth -= 1,
            None if byte == b'>' && bracket_depth == 0 => return Some(&rest[idx + 1..]),
            None => {}
        }
    }
    None
}

fn read_svg(bytes: &[u8]) -> Result<RgbaImage, String> {
    if bytes.len() > LARGEST_SVG {
        return Err("that SVG is too large (256 KB max)".to_owned());
    }
    let text = str::from_utf8(bytes).map_err(|_| "that SVG isn't readable text".to_owned())?;
    check_svg_xml(text)?;
    let options = Options {
        resources_dir: None,
        image_href_resolver: ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Options::default()
    };
    let tree =
        Tree::from_str(text, &options).map_err(|_| "that SVG couldn't be read".to_owned())?;
    let size = tree.size();
    let (width, height) = (size.width(), size.height());
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err("that SVG has no usable size".to_owned());
    }
    let (short, long) = (width.min(height), width.max(height));
    if long > short * 2.0 {
        return Err("choose a square-ish image".to_owned());
    }
    let mut nodes = 0usize;
    let mut segments = 0usize;
    check_group(tree.root(), &mut nodes, &mut segments)?;
    let side = DRAWN as f32;
    let scale = side / long;
    let middle = |length: f32| (side - length * scale) / 2.0;
    let place = Transform::from_scale(scale, scale).post_translate(middle(width), middle(height));
    let mut pixmap =
        Pixmap::new(DRAWN, DRAWN).ok_or_else(|| "that SVG couldn't be drawn".to_owned())?;
    resvg::render(&tree, place, &mut pixmap.as_mut());
    let mut rgba = RgbaImage::new(DRAWN, DRAWN);
    for (at, pixel) in pixmap.pixels().iter().enumerate() {
        let color = pixel.demultiply();
        let x = (at as u32) % DRAWN;
        let y = (at as u32) / DRAWN;
        rgba.put_pixel(
            x,
            y,
            Rgba([color.red(), color.green(), color.blue(), color.alpha()]),
        );
    }
    Ok(rgba)
}

fn check_group(group: &Group, nodes: &mut usize, segments: &mut usize) -> Result<(), String> {
    if !group.filters().is_empty() || group.mask().is_some() {
        return Err("that SVG uses effects meh doesn't allow in icons".to_owned());
    }
    if let Some(clip) = group.clip_path() {
        check_group(clip.root(), nodes, segments)?;
    }
    for child in group.children() {
        *nodes += 1;
        if *nodes > MOST_SVG_NODES {
            return Err("that SVG is too complex for an icon".to_owned());
        }
        match child {
            Node::Group(inner) => check_group(inner, nodes, segments)?,
            Node::Path(path) => {
                *segments = segments.saturating_add(path.data().verbs().len());
                if *segments > MOST_SVG_SEGMENTS {
                    return Err("that SVG is too complex for an icon".to_owned());
                }
                if let Some(fill) = path.fill()
                    && matches!(fill.paint(), Paint::Pattern(_))
                {
                    return Err("that SVG uses patterns meh doesn't allow in icons".to_owned());
                }
                if let Some(stroke) = path.stroke() {
                    if stroke.dasharray().is_some() {
                        return Err(
                            "that SVG uses dashed strokes meh doesn't allow in icons".to_owned()
                        );
                    }
                    if matches!(stroke.paint(), Paint::Pattern(_)) {
                        return Err("that SVG uses patterns meh doesn't allow in icons".to_owned());
                    }
                }
            }
            Node::Image(_) => {
                return Err("that SVG embeds an image meh doesn't allow in icons".to_owned());
            }
            Node::Text(text) => check_group(text.flattened(), nodes, segments)?,
        }
    }
    Ok(())
}

fn read_raster(bytes: &[u8], largest_side: u32, max_memory: u64) -> Result<RgbaImage, String> {
    if bytes.starts_with(ICO) {
        let (header, picture) =
            largest_in(bytes).ok_or_else(|| "that ICO file couldn't be read".to_owned())?;
        if picture.starts_with(PNG) {
            return decoded(picture, ImageFormat::Png, largest_side, max_memory);
        }
        return decoded(
            &[&header, picture].concat(),
            ImageFormat::Ico,
            largest_side,
            max_memory,
        );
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
        _ => return Err("choose a PNG, JPEG, WebP, ICO, or SVG image".to_owned()),
    };
    decoded(bytes, format, largest_side, max_memory)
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

fn decoded(
    bytes: &[u8],
    format: ImageFormat,
    largest_side: u32,
    max_memory: u64,
) -> Result<RgbaImage, String> {
    let mut header_limits = Limits::default();
    header_limits.max_image_width = None;
    header_limits.max_image_height = None;
    header_limits.max_alloc = Some(max_memory);
    let mut probe = ImageReader::with_format(Cursor::new(bytes), format);
    probe.limits(header_limits);
    let (width, height) = probe
        .into_dimensions()
        .map_err(|_| "that image couldn't be read".to_owned())?;
    let (short, long) = (width.min(height), width.max(height));
    if short < SMALLEST {
        return Err("that image is too small (at least 16×16)".to_owned());
    }
    if long > largest_side {
        return Err(format!(
            "that image is too large (at most {largest_side}×{largest_side})"
        ));
    }
    if long > short * 2 {
        return Err("choose a square-ish image".to_owned());
    }
    let rgba_bytes = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(4);
    if rgba_bytes > max_memory {
        return Err(format!(
            "that image is too large (at most {largest_side}×{largest_side})"
        ));
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(largest_side);
    limits.max_image_height = Some(largest_side);
    limits.max_alloc = Some(max_memory);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    let decoder = reader
        .into_decoder()
        .map_err(|_| "that image couldn't be read".to_owned())?;
    DynamicImage::from_decoder(decoder)
        .map(DynamicImage::into_rgba8)
        .map_err(|_| "that image couldn't be decoded".to_owned())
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

fn is_opaque(picture: &RgbaImage) -> bool {
    let total = u64::from(picture.width()) * u64::from(picture.height());
    let opaque = picture.pixels().filter(|pixel| pixel[3] >= OPAQUE).count() as u64;
    opaque * 10 >= total * 9
}

fn fades_on(panel: [f32; 3], picture: &RgbaImage) -> bool {
    if is_opaque(picture) {
        return false;
    }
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

#[cfg(any(test, feature = "test"))]
pub mod test_support {
    use super::*;

    pub const RED: [u8; 4] = [220, 40, 30, 255];
    const NOTHING: [u8; 4] = [0; 4];

    pub fn dot(side: u32, colour: [u8; 4]) -> RgbaImage {
        let quarter = side / 4;
        let is_in = move |at| (quarter..side - quarter).contains(&at);
        RgbaImage::from_fn(side, side, |x, y| {
            Rgba(match is_in(x) && is_in(y) {
                true => colour,
                false => NOTHING,
            })
        })
    }

    pub fn png(picture: &RgbaImage) -> Vec<u8> {
        let mut bytes = Cursor::new(vec![]);
        DynamicImage::from(picture.clone())
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }
}

#[cfg(test)]
mod tests;

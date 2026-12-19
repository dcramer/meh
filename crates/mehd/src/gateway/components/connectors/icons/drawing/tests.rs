use super::*;
use std::io::Write as _;

const RED: [u8; 4] = [220, 40, 30, 255];
const NOTHING: [u8; 4] = [0; 4];

fn picture(width: u32, height: u32, of: impl Fn(u32, u32) -> [u8; 4]) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| Rgba(of(x, y)))
}

fn dot(side: u32, colour: [u8; 4]) -> RgbaImage {
    let quarter = side / 4;
    let is_in = move |at| (quarter..side - quarter).contains(&at);
    picture(side, side, move |x, y| match is_in(x) && is_in(y) {
        true => colour,
        false => NOTHING,
    })
}

fn bytes_of(picture: &RgbaImage, format: ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(vec![]);
    let picture = DynamicImage::from(picture.clone());
    let picture = match format {
        ImageFormat::Jpeg => picture.into_rgb8().into(),
        _ => picture,
    };
    picture.write_to(&mut bytes, format).unwrap();
    bytes.into_inner()
}

fn png(picture: &RgbaImage) -> Vec<u8> {
    bytes_of(picture, ImageFormat::Png)
}

fn ico(entries: &[(u8, &[u8])]) -> Vec<u8> {
    let mut ico = vec![0, 0, 1, 0, entries.len() as u8, 0];
    let mut start = 6 + 16 * entries.len();
    for (side, picture) in entries {
        ico.extend([*side, *side, 0, 0, 1, 0, 32, 0]);
        ico.extend((picture.len() as u32).to_le_bytes());
        ico.extend((start as u32).to_le_bytes());
        start += picture.len();
    }
    entries.iter().for_each(|(_, picture)| ico.extend(*picture));
    ico
}

fn bitmap(side: u32, colour: [u8; 4]) -> Vec<u8> {
    let mut bitmap = vec![40, 0, 0, 0];
    bitmap.extend(side.to_le_bytes());
    bitmap.extend((side * 2).to_le_bytes());
    bitmap.extend([1, 0, 32, 0]);
    bitmap.extend([0; 24]);
    let [red, green, blue, alpha] = colour;
    for at in 0..side * side {
        bitmap.extend(match at % side < side / 2 {
            true => [blue, green, red, alpha],
            false => NOTHING,
        });
    }
    bitmap.extend(vec![0; (side.div_ceil(32) * 4 * side) as usize]);
    bitmap
}

fn chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut crc = flate2::Crc::new();
    crc.update(name);
    crc.update(data);
    let length = (data.len() as u32).to_be_bytes();
    [&length, name.as_slice(), data, &crc.sum().to_be_bytes()].concat()
}

fn squeezed(bytes: usize) -> Vec<u8> {
    let mut squeezing = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::new(9));
    let zeros = vec![0; 64 * 1024];
    for _ in 0..bytes / zeros.len() {
        squeezing.write_all(&zeros).unwrap();
    }
    squeezing.finish().unwrap()
}

fn drawn_back(found: &Found) -> RgbaImage {
    let png = &found.drawn.png.0;
    image::load_from_memory_with_format(png, ImageFormat::Png)
        .unwrap()
        .into_rgba8()
}

#[test]
fn each_format_becomes_a_small_png() {
    let red = dot(200, RED);
    for format in [
        ImageFormat::Png,
        ImageFormat::Ico,
        ImageFormat::Jpeg,
        ImageFormat::WebP,
    ] {
        let found = draw(&bytes_of(&red, format)).unwrap_or_else(|| panic!("{format:?}"));
        let drawn = drawn_back(&found);
        assert_eq!((found.side, drawn.dimensions()), (200, (64, 64)));
        let middle = drawn.get_pixel(32, 32).0;
        let is_close = middle.iter().zip(RED).all(|(a, b)| a.abs_diff(b) < 12);
        assert!(is_close, "{format:?} {middle:?}");
        assert_eq!(found.drawn.icon.sum, sum_of(&found.drawn.png.0));
    }
}

#[test]
fn nothing_else_is_read() {
    let mut half = png(&dot(64, RED));
    half.truncate(half.len() / 2);
    let red = dot(64, RED);
    for bytes in [
        b"".to_vec(),
        b"<!doctype html>".to_vec(),
        b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec(),
        b"GIF89a".to_vec(),
        PNG.to_vec(),
        ICO.to_vec(),
        ico(&[]),
        ico(&[(64, b"")]),
        b"RIFF\0\0\0\0WEBP".to_vec(),
        vec![0xFF, 0xD8, 0xFF],
        half,
        {
            let mut far = ico(&[(64, &png(&red))]);
            far[6 + 12..6 + 16].copy_from_slice(&u32::MAX.to_le_bytes());
            far
        },
    ] {
        assert!(
            draw(&bytes).is_none(),
            "{:?}",
            &bytes[..bytes.len().min(16)]
        );
    }
}

#[test]
fn an_icon_has_to_be_of_a_sensible_size() {
    let is_drawn = |width, height| {
        let striped = picture(width, height, |x, _| if x % 2 == 0 { RED } else { NOTHING });
        draw(&png(&striped)).is_some()
    };
    for (width, height) in [(16, 16), (1024, 1024), (128, 64), (64, 128)] {
        assert!(is_drawn(width, height), "{width}x{height}");
    }
    for (width, height) in [(1, 1), (15, 15), (1025, 1025), (1025, 600), (129, 64)] {
        assert!(!is_drawn(width, height), "{width}x{height}");
    }
}

#[test]
fn a_file_that_says_it_is_huge_is_not_unpacked() {
    let huge = |side: u32| {
        let size = [side.to_be_bytes(), side.to_be_bytes()].concat();
        let header = [&size, [8, 6, 0, 0, 0].as_slice()].concat();
        let data = chunk(b"IDAT", &squeezed(8 * 1024 * 1024));
        [PNG, &chunk(b"IHDR", &header), &data, &chunk(b"IEND", b"")].concat()
    };
    for side in [1025, 30_000, u32::MAX] {
        assert!(draw(&huge(side)).is_none());
        assert!(draw(&ico(&[(0, &huge(side))])).is_none());
    }
}

#[test]
fn a_png_inside_an_ico_is_read_as_one_so_it_has_the_same_limits() {
    let small = png(&dot(64, RED));
    let holds_both = ico(&[(16, b"small"), (64, &small)]);
    let (_, inside) = largest_in(&holds_both).unwrap();
    assert_eq!(inside, small);
    let header_ends = PNG.len() + 25;
    let profile = [b"a\0\0".as_slice(), &squeezed(MOST_MEMORY as usize * 4)].concat();
    let profile = chunk(b"iCCP", &profile);
    let swollen = [&small[..header_ends], &profile, &small[header_ends..]].concat();
    assert!(swollen.len() < 128 * 1024);
    let alone = draw(&swollen).unwrap().drawn;
    assert_eq!(draw(&ico(&[(64, &swollen)])).unwrap().drawn, alone);
}

#[test]
fn a_png_without_transparency_is_read_inside_an_ico_too() {
    let solid = DynamicImage::from(picture(64, 64, |x, _| [x as u8, 40, 30, 255])).into_rgb8();
    let mut bytes = Cursor::new(vec![]);
    solid.write_to(&mut bytes, ImageFormat::Png).unwrap();
    assert!(draw(&ico(&[(64, &bytes.into_inner())])).is_some());
}

#[cfg(target_os = "linux")]
#[test]
fn a_file_made_to_swell_takes_little_memory() {
    let most_so_far = || {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let line = status.lines().find(|line| line.starts_with("VmHWM:"));
        let number = line.unwrap().split_whitespace().nth(1).unwrap();
        number.parse::<u64>().unwrap() * 1024
    };
    let small = png(&dot(64, RED));
    let header_ends = PNG.len() + 25;
    let profile = [b"a\0\0".as_slice(), &squeezed(256 * 1024 * 1024)].concat();
    let profile = chunk(b"iCCP", &profile);
    let swollen = [&small[..header_ends], &profile, &small[header_ends..]].concat();
    assert!(swollen.len() < 512 * 1024);
    for (what, file) in [
        ("alone", swollen.clone()),
        ("inside", ico(&[(64, &swollen)])),
    ] {
        let before = most_so_far();
        assert!(draw(&file).is_some(), "{what}");
        let took = most_so_far() - before;
        assert!(took < MOST_MEMORY * 3, "{what}: {took}");
    }
}

#[test]
fn an_ico_gives_its_largest_whatever_it_holds() {
    let (small, large) = (png(&dot(16, [0, 0, 255, 255])), bitmap(48, RED));
    let found = draw(&ico(&[(16, &small), (48, &large)])).unwrap();
    assert_eq!(found.side, 48);
    assert_eq!(drawn_back(&found).get_pixel(4, 4).0, RED);
}

#[test]
fn a_blank_icon_is_none() {
    for (what, blank) in [
        ("transparent", picture(64, 64, |_, _| NOTHING)),
        ("nearly", picture(64, 64, |_, _| [255, 255, 255, 3])),
        ("white", picture(64, 64, |_, _| [255; 4])),
        ("almost white", {
            picture(64, 64, |x, _| [250 + (x % 5) as u8, 255, 255, 255])
        }),
        ("a speck", {
            picture(64, 64, |x, y| if x + y < 4 { RED } else { NOTHING })
        }),
    ] {
        assert!(draw(&png(&blank)).is_none(), "{what}");
    }
    assert!(draw(&png(&dot(64, [255; 4]))).is_some());
}

#[test]
fn see_through_edges_keep_their_colour_and_a_wide_one_stays_wide() {
    let half = picture(128, 128, |x, _| match x % 4 {
        0 => [255, 0, 0, 255],
        _ => [0, 255, 0, 0],
    });
    let drawn = shrunk(&half, 64);
    let edge = drawn.get_pixel(0, 0).0;
    assert_eq!((edge, drawn.get_pixel(1, 0).0), ([255, 0, 0, 128], NOTHING));
    let wide = shrunk(&picture(128, 64, |_, _| RED), 64);
    let at = |y| wide.get_pixel(32, y).0;
    assert_eq!(
        [at(15), at(16), at(47), at(48)],
        [NOTHING, RED, RED, NOTHING]
    );
}

#[test]
fn it_says_where_an_icon_would_vanish() {
    let fades = |colour: [u8; 4]| {
        let icon = draw(&png(&dot(64, colour))).unwrap().drawn.icon;
        (icon.fades_on_dark, icon.fades_on_light)
    };
    assert_eq!(fades([24, 23, 23, 255]), (true, false));
    assert_eq!(fades([255, 255, 255, 255]), (false, true));
    assert_eq!(fades(RED), (false, false));
}

#[test]
fn the_most_detailed_icon_still_fits() {
    let noise = |x: u32, y: u32| {
        let mix = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(1_597_334_677))
            .wrapping_mul(3_266_489_917);
        (mix ^ (mix >> 15)).to_le_bytes()
    };
    let found = draw(&png(&picture(64, 64, noise))).unwrap();
    assert!(found.drawn.png.0.len() <= MOST_DRAWN_BYTES);
    assert_eq!(drawn_back(&found).width(), DRAWN_SMALLER);
}

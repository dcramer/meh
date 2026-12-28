use super::{CHUNK_HEADER, Glb, HEADER, VERSION, chunk};
use crate::images::{self, decode};
use meh_proto::content::Size;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const QUALITY: u8 = 85;
const MOST_WORDS: usize = 4 * 1024 * 1024;
const MOST_PIXELS: u64 = 4096 * 4096;
const WORTH_IT: f64 = 0.9;
const PNG: &[u8] = b"\x89PNG";

fn as_jpeg(png: &[u8]) -> Option<Vec<u8>> {
    let size = Size::of_image(png)?;
    let pixels = u64::from(size.width) * u64::from(size.height);
    if !png.starts_with(PNG) || pixels > MOST_PIXELS {
        return None;
    }
    let small = decode::decode(png, |size| size).ok()?.small;
    if small.is_see_through() {
        return None;
    }
    let bytes = images::jpeg(&small, QUALITY, None).ok()?;
    (bytes.len() < png.len()).then_some(bytes)
}

fn padded(bytes: &mut Vec<u8>, with: u8) {
    bytes.resize(bytes.len().next_multiple_of(4), with);
}

pub fn compress_textures(bytes: &[u8]) -> Option<Vec<u8>> {
    let glb = Glb::checked(bytes).ok()?;
    let words = &bytes[chunk(bytes, HEADER, *b"JSON")?];
    if words.len() > MOST_WORDS {
        return None;
    }
    let mut about: Value = serde_json::from_slice(words).ok()?;
    let used = glb.model.accessors.iter().filter_map(|its| its.buffer_view);
    let used: BTreeSet<_> = used.collect();
    let mut drawn = BTreeMap::new();
    for (at, image) in glb.model.images.iter().enumerate() {
        let Some(view) = image.buffer_view.filter(|view| !used.contains(view)) else {
            continue;
        };
        let its = drawn
            .entry(view)
            .or_insert_with(|| glb.view(view).and_then(as_jpeg));
        if its.is_some() {
            about["images"][at]["mimeType"] = json!("image/jpeg");
        }
    }
    let mut binary = vec![];
    for at in 0..glb.model.buffer_views.len() {
        let new = drawn.get(&at).and_then(Option::as_deref);
        let its = new.or_else(|| glb.view(at))?;
        padded(&mut binary, 0);
        let view = &mut about["bufferViews"][at];
        view["byteOffset"] = json!(binary.len());
        view["byteLength"] = json!(its.len());
        binary.extend_from_slice(its);
        if binary.len() > bytes.len() {
            return None;
        }
    }
    padded(&mut binary, 0);
    about.get_mut("buffers")?.get_mut(0)?["byteLength"] = json!(binary.len());
    let mut words = serde_json::to_vec(&about).ok()?;
    padded(&mut words, b' ');
    let whole = HEADER + 2 * CHUNK_HEADER + words.len() + binary.len();
    if whole as f64 > bytes.len() as f64 * WORTH_IT {
        return None;
    }
    let long = |bytes: &[u8]| Some(u32::try_from(bytes.len()).ok()?.to_le_bytes());
    let parts: [&[u8]; 9] = [
        b"glTF",
        &VERSION.to_le_bytes(),
        &u32::try_from(whole).ok()?.to_le_bytes(),
        &long(&words)?,
        b"JSON",
        &words,
        &long(&binary)?,
        b"BIN\0",
        &binary,
    ];
    Some(parts.concat())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageFormat, load_from_memory};
    use meh_testing::media::{Builds, file, glb, noise, picture};

    const SHAPE: [f32; 9] = [0., 0., 0., 1., 0., 0., 0., 1., 0.];

    fn with(texture: &DynamicImage) -> Vec<u8> {
        let mut built = Builds::new();
        let texture = built.file(&file(texture, ImageFormat::Png));
        let position = built.floats("VEC3", 3, &SHAPE);
        built.about["images"] = json!([{"bufferView": texture, "mimeType": "image/png"}]);
        built.about["meshes"] = json!([{"primitives": [{"attributes": {"POSITION": position}}]}]);
        built.about["extras"] = json!({"kept": "as it was"});
        built.done()
    }

    #[test]
    fn its_textures_get_lighter_and_the_rest_stays() {
        let opaque = noise(300, 200).to_rgb8().into();
        let whole = with(&opaque);
        let light = compress_textures(&whole).unwrap();
        assert!(light.len() < whole.len() * 9 / 10);
        assert_eq!(
            compress_textures(&whole).as_ref(),
            Some(&light),
            "it goes on after a break"
        );
        let [before, after] = [&whole, &light].map(|its| Glb::checked(its).unwrap());
        assert_eq!(before.view(1), after.view(1));
        let texture = load_from_memory(after.view(0).unwrap()).unwrap();
        assert_eq!((texture.width(), texture.height()), (300, 200));
        let about = chunk(&light, HEADER, *b"JSON").unwrap();
        let about: Value = serde_json::from_slice(&light[about]).unwrap();
        assert_eq!(about["images"][0]["mimeType"], "image/jpeg");
        assert_eq!(about["extras"]["kept"], "as it was");
    }

    #[test]
    fn one_with_nothing_to_save_has_no_lighter_copy() {
        assert_eq!(
            compress_textures(&with(&noise(300, 200))),
            None,
            "it's see-through"
        );
        assert_eq!(compress_textures(&with(&picture(8, 8))), None);
        assert_eq!(compress_textures(b"glTF"), None);
    }

    #[test]
    fn one_that_doesnt_say_how_long_it_is_has_no_lighter_copy() {
        let whole = with(&noise(300, 200).to_rgb8().into());
        let words = chunk(&whole, HEADER, *b"JSON").unwrap();
        let binary = chunk(&whole, words.end, *b"BIN\0").unwrap();
        let mut about: Value = serde_json::from_slice(&whole[words]).unwrap();
        for buffers in [json!([]), json!([7])] {
            about["buffers"] = buffers;
            assert_eq!(
                compress_textures(&glb(&about, &whole[binary.clone()])),
                None
            );
        }
        about.as_object_mut().unwrap().remove("buffers");
        assert_eq!(compress_textures(&glb(&about, &whole[binary])), None);
    }
}

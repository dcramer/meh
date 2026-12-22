use meh_proto::content::Size;
use serde::Deserialize;
use std::ops::Range;

const MOST_TRIANGLES: u64 = 2_000_000;
const MOST_TEXTURE_PIXELS: u64 = 64 * 1024 * 1024;
const HEADER: usize = 12;
const CHUNK_HEADER: usize = 8;
const VERSION: u32 = 2;
const DRAWN: [&str; 19] = [
    "EXT_materials_bump",
    "EXT_texture_webp",
    "KHR_lights_punctual",
    "KHR_materials_anisotropy",
    "KHR_materials_clearcoat",
    "KHR_materials_diffuse_roughness",
    "KHR_materials_dispersion",
    "KHR_materials_emissive_strength",
    "KHR_materials_ior",
    "KHR_materials_iridescence",
    "KHR_materials_sheen",
    "KHR_materials_specular",
    "KHR_materials_transmission",
    "KHR_materials_unlit",
    "KHR_materials_volume",
    "KHR_mesh_quantization",
    "KHR_texture_transform",
    "KHR_materials_variants",
    "KHR_xmp_json_ld",
];

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Model {
    extensions_required: Vec<String>,
    nodes: Vec<Node>,
    meshes: Vec<Mesh>,
    accessors: Vec<Accessor>,
    buffer_views: Vec<View>,
    buffers: Vec<Linked>,
    images: Vec<Linked>,
}

#[derive(Deserialize)]
struct Node {
    mesh: Option<usize>,
}

#[derive(Deserialize)]
struct Mesh {
    primitives: Vec<Primitive>,
}

#[derive(Deserialize)]
struct Primitive {
    attributes: Attributes,
    indices: Option<usize>,
}

#[derive(Deserialize)]
struct Attributes {
    #[serde(rename = "POSITION")]
    position: Option<usize>,
}

#[derive(Deserialize)]
struct Accessor {
    count: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct View {
    #[serde(default)]
    byte_offset: usize,
    byte_length: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Linked {
    uri: Option<String>,
    buffer_view: Option<usize>,
}

pub fn is_one(bytes: &[u8]) -> bool {
    bytes.starts_with(b"glTF")
}

pub fn check(bytes: &[u8]) -> Result<(), String> {
    let (model, binary) = read(bytes).ok_or("is damaged, or isn't glTF 2.0")?;
    if let Some(needed) = model.needs_what_isnt_drawn() {
        return Err(format!(
            "needs {needed}, which can't be shown. Export it without that, such as with no \
             compression"
        ));
    }
    if model.leads_to_other_files() {
        return Err("needs other files. Export it as one .glb with everything in it".into());
    }
    let triangles = model.triangles();
    if triangles == 0 {
        return Err("has nothing in it to show".into());
    }
    if triangles > MOST_TRIANGLES {
        return Err(format!(
            "has {triangles} triangles, and at most {MOST_TRIANGLES} can be shown. Decimate a copy"
        ));
    }
    if model.texture_pixels(binary) > MOST_TEXTURE_PIXELS {
        let side = MOST_TEXTURE_PIXELS.isqrt();
        return Err(format!(
            "has larger textures than can be shown, which is {side} × {side} pixels for all of \
             them together. Make them smaller in a copy"
        ));
    }
    Ok(())
}

fn read(bytes: &[u8]) -> Option<(Model, &[u8])> {
    let is_right = word(bytes, 4)? == VERSION && word(bytes, 8)? as usize == bytes.len();
    if !is_right {
        return None;
    }
    let about = chunk(bytes, HEADER, *b"JSON")?;
    let model = serde_json::from_slice(&bytes[about.clone()]).ok()?;
    let binary = chunk(bytes, about.end, *b"BIN\0").map_or(&[][..], |at| &bytes[at]);
    Some((model, binary))
}

fn chunk(bytes: &[u8], at: usize, kind: [u8; 4]) -> Option<Range<usize>> {
    let long = word(bytes, at)? as usize;
    let start = at + CHUNK_HEADER;
    let whole = start..start.checked_add(long)?;
    let is_it = bytes.get(at + 4..start)? == kind && whole.end <= bytes.len();
    is_it.then_some(whole)
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    let four = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(four.try_into().ok()?))
}

impl Model {
    fn needs_what_isnt_drawn(&self) -> Option<&str> {
        let mut needed = self.extensions_required.iter().map(String::as_str);
        needed.find(|name| !DRAWN.contains(name))
    }

    fn leads_to_other_files(&self) -> bool {
        let is_inside = |uri: &String| uri.starts_with("data:");
        self.buffers.iter().any(|buffer| buffer.uri.is_some())
            || (self.images.iter())
                .any(|image| image.uri.as_ref().is_some_and(|uri| !is_inside(uri)))
    }

    fn triangles(&self) -> u64 {
        let of_each: Vec<u64> = self
            .meshes
            .iter()
            .map(|mesh| self.triangles_of(mesh))
            .collect();
        let drawn = self.nodes.iter().filter_map(|node| node.mesh);
        drawn
            .filter_map(|mesh| of_each.get(mesh))
            .fold(0, |sum, more| sum.saturating_add(*more))
    }

    fn triangles_of(&self, mesh: &Mesh) -> u64 {
        let corners = |part: &Primitive| {
            let accessor = part.indices.or(part.attributes.position)?;
            Some(self.accessors.get(accessor)?.count)
        };
        let all = mesh.primitives.iter().filter_map(corners);
        all.fold(0, |sum: u64, corners| {
            sum.saturating_add(corners.div_ceil(3))
        })
    }

    fn texture_pixels(&self, binary: &[u8]) -> u64 {
        let size = |image: &Linked| {
            let view = self.buffer_views.get(image.buffer_view?)?;
            let end = view.byte_offset.checked_add(view.byte_length)?;
            Size::of_image(binary.get(view.byte_offset..end)?)
        };
        let pixels = |size: Size| u64::from(size.width) * u64::from(size.height);
        self.images.iter().filter_map(size).map(pixels).sum()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::{Value, json};

    pub fn glb(about: &Value, binary: &[u8]) -> Vec<u8> {
        let mut about = about.to_string().into_bytes();
        about.resize(about.len().next_multiple_of(4), b' ');
        let long = |bytes: &[u8]| u32::try_from(bytes.len()).unwrap().to_le_bytes();
        let mut chunks = [&long(&about)[..], b"JSON", &about].concat();
        if !binary.is_empty() {
            chunks.extend([&long(binary)[..], b"BIN\0", binary].concat());
        }
        let whole = u32::try_from(HEADER + chunks.len()).unwrap();
        [
            b"glTF",
            &2u32.to_le_bytes()[..],
            &whole.to_le_bytes(),
            &chunks,
        ]
        .concat()
    }

    pub fn cube() -> Value {
        json!({
            "asset": {"version": "2.0"},
            "nodes": [{"mesh": 0}, {"name": "Camera"}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1}]}],
            "accessors": [{"count": 24}, {"count": 36}],
            "buffers": [{"byteLength": 840}],
        })
    }

    fn cube_with(what: &str, value: Value) -> Vec<u8> {
        let mut about = cube();
        about[what] = value;
        glb(&about, b"")
    }

    #[test]
    fn what_the_viewer_can_draw_is_let_through() {
        assert_eq!(check(&glb(&cube(), b"")), Ok(()));
        let clear = json!(["KHR_materials_transmission"]);
        assert_eq!(check(&cube_with("extensionsRequired", clear)), Ok(()));
        let inside = json!([{"uri": "data:image/png;base64,AAAA"}]);
        assert_eq!(check(&cube_with("images", inside)), Ok(()));
    }

    #[test]
    fn what_it_cant_draw_is_refused_in_words() {
        let many = json!([{"count": 24}, {"count": 6_000_003}]);
        let draco = json!(["KHR_draco_mesh_compression"]);
        for (wrong, why) in [
            (cube_with("extensionsRequired", draco), "KHR_draco"),
            (
                cube_with("images", json!([{"uri": "wood.png"}])),
                "other files",
            ),
            (
                cube_with("buffers", json!([{"uri": "a.bin"}])),
                "other files",
            ),
            (cube_with("nodes", json!([])), "nothing in it"),
            (cube_with("accessors", many), "2000001 triangles"),
            (b"glTF".to_vec(), "damaged"),
            (glb(&cube(), b"")[..90].to_vec(), "damaged"),
            (glb(&json!(7), b""), "damaged"),
        ] {
            let said = check(&wrong).unwrap_err();
            assert!(said.contains(why), "{said}");
        }
    }

    #[test]
    fn a_mesh_counts_as_often_as_its_drawn() {
        let accessors = json!([{"count": 24}, {"count": 3_000}]);
        let mut about = cube();
        about["accessors"] = accessors;
        about["nodes"] = json!(vec![json!({"mesh": 0}); 2_001]);
        let said = check(&glb(&about, b"")).unwrap_err();
        assert!(said.contains("2001000 triangles"), "{said}");
    }

    #[test]
    fn textures_are_measured_together() {
        let png = |side: u32| {
            let side = side.to_be_bytes();
            [&b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..], &side, &side].concat()
        };
        let with = |side: u32| {
            let mut about = cube();
            about["images"] = json!([{"bufferView": 0}, {"bufferView": 0}]);
            about["bufferViews"] = json!([{"byteLength": 24}]);
            glb(&about, &png(side))
        };
        assert_eq!(check(&with(4096)), Ok(()));
        let said = check(&with(8192)).unwrap_err();
        assert!(said.contains("larger textures"), "{said}");
    }
}

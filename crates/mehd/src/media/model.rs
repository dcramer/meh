mod lighter;
mod numbers;
mod pose;
mod space;
mod still;

use meh_proto::content::Size;
use serde::Deserialize;
use std::ops::Range;

pub use lighter::lighter;
pub use still::still;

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
    scene: usize,
    scenes: Vec<Scene>,
    nodes: Vec<Node>,
    skins: Vec<Skin>,
    animations: Vec<Animation>,
    meshes: Vec<Mesh>,
    materials: Vec<Material>,
    textures: Vec<Texture>,
    accessors: Vec<Accessor>,
    buffer_views: Vec<View>,
    buffers: Vec<Linked>,
    images: Vec<Linked>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Scene {
    nodes: Vec<usize>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Node {
    mesh: Option<usize>,
    skin: Option<usize>,
    children: Vec<usize>,
    matrix: Option<[f32; 16]>,
    translation: Option<[f32; 3]>,
    rotation: Option<[f32; 4]>,
    scale: Option<[f32; 3]>,
    weights: Option<Vec<f32>>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Skin {
    inverse_bind_matrices: Option<usize>,
    joints: Vec<usize>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Animation {
    channels: Vec<Channel>,
    samplers: Vec<Sampler>,
}

#[derive(Deserialize)]
struct Channel {
    sampler: usize,
    target: Target,
}

#[derive(Deserialize)]
struct Target {
    node: Option<usize>,
    path: String,
}

#[derive(Deserialize)]
struct Sampler {
    output: usize,
    #[serde(default)]
    interpolation: String,
}

#[derive(Deserialize)]
struct Mesh {
    primitives: Vec<Primitive>,
    #[serde(default)]
    weights: Vec<f32>,
}

#[derive(Deserialize)]
struct Primitive {
    attributes: Attributes,
    indices: Option<usize>,
    material: Option<usize>,
    mode: Option<u32>,
    #[serde(default)]
    targets: Vec<Shape>,
}

#[derive(Deserialize)]
struct Shape {
    #[serde(rename = "POSITION")]
    position: Option<usize>,
}

#[derive(Deserialize)]
struct Attributes {
    #[serde(rename = "POSITION")]
    position: Option<usize>,
    #[serde(rename = "NORMAL")]
    normal: Option<usize>,
    #[serde(rename = "TEXCOORD_0")]
    first_places: Option<usize>,
    #[serde(rename = "TEXCOORD_1")]
    second_places: Option<usize>,
    #[serde(rename = "COLOR_0")]
    colour: Option<usize>,
    #[serde(rename = "JOINTS_0")]
    joints: Option<usize>,
    #[serde(rename = "WEIGHTS_0")]
    weights: Option<usize>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Material {
    pbr_metallic_roughness: Surface,
    emissive_factor: [f32; 3],
    emissive_texture: Option<Covered>,
    alpha_mode: String,
    alpha_cutoff: Option<f32>,
    double_sided: bool,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Surface {
    base_color_factor: Option<[f32; 4]>,
    base_color_texture: Option<Covered>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Covered {
    index: usize,
    tex_coord: usize,
    extensions: Moves,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Moves {
    #[serde(rename = "KHR_texture_transform")]
    moved: Option<Moved>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Moved {
    offset: [f32; 2],
    rotation: f32,
    scale: Option<[f32; 2]>,
    tex_coord: Option<usize>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Texture {
    source: Option<usize>,
    extensions: Others,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Others {
    #[serde(rename = "EXT_texture_webp")]
    webp: Option<Source>,
}

#[derive(Deserialize)]
struct Source {
    source: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Accessor {
    buffer_view: Option<usize>,
    #[serde(default)]
    byte_offset: usize,
    #[serde(default)]
    component_type: u32,
    #[serde(default)]
    normalized: bool,
    count: u64,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    min: Vec<f32>,
    #[serde(default)]
    max: Vec<f32>,
    sparse: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct View {
    #[serde(default)]
    buffer: usize,
    #[serde(default)]
    byte_offset: usize,
    byte_length: usize,
    byte_stride: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Linked {
    uri: Option<String>,
    buffer_view: Option<usize>,
}

struct Glb<'a> {
    model: Model,
    binary: &'a [u8],
}

impl<'a> Glb<'a> {
    fn checked(bytes: &'a [u8]) -> Result<Self, String> {
        check(bytes)?;
        let (model, binary) = read(bytes).ok_or("is damaged")?;
        Ok(Self { model, binary })
    }

    fn view(&self, at: usize) -> Option<&'a [u8]> {
        let view = self
            .model
            .buffer_views
            .get(at)
            .filter(|view| view.buffer == 0)?;
        let end = view.byte_offset.checked_add(view.byte_length)?;
        self.binary.get(view.byte_offset..end)
    }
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

impl Mesh {
    fn shapes(&self) -> usize {
        let of_each = self.primitives.iter().map(|its| its.targets.len());
        of_each.max().unwrap_or(0)
    }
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
        let all = self.images.iter().filter_map(size).map(pixels);
        all.fold(0, u64::saturating_add)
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

    #[derive(Default)]
    pub struct Builds {
        pub about: Value,
        binary: Vec<u8>,
    }

    impl Builds {
        pub fn new() -> Self {
            let about = json!({
                "asset": {"version": "2.0"},
                "scenes": [{"nodes": [0]}],
                "nodes": [{"mesh": 0}],
                "accessors": [],
                "bufferViews": [],
            });
            let binary = vec![];
            Self { about, binary }
        }

        pub fn file(&mut self, bytes: &[u8]) -> usize {
            let start = self.binary.len().next_multiple_of(4);
            self.binary.resize(start, 0);
            self.binary.extend_from_slice(bytes);
            let views = self.about["bufferViews"].as_array_mut().unwrap();
            let its = json!({"buffer": 0, "byteOffset": start, "byteLength": bytes.len()});
            views.push(its);
            views.len() - 1
        }

        pub fn floats(&mut self, kind: &str, each: usize, all: &[f32]) -> usize {
            let bytes: Vec<u8> = all.iter().flat_map(|one| one.to_le_bytes()).collect();
            self.numbers(kind, 5126, all.len() / each, &bytes)
        }

        pub fn shorts(&mut self, kind: &str, each: usize, all: &[u16]) -> usize {
            let bytes: Vec<u8> = all.iter().flat_map(|one| one.to_le_bytes()).collect();
            self.numbers(kind, 5123, all.len() / each, &bytes)
        }

        fn numbers(&mut self, kind: &str, holds: u32, count: usize, bytes: &[u8]) -> usize {
            let view = self.file(bytes);
            let all = self.about["accessors"].as_array_mut().unwrap();
            let its =
                json!({"bufferView": view, "componentType": holds, "count": count, "type": kind});
            all.push(its);
            all.len() - 1
        }

        pub fn done(mut self) -> Vec<u8> {
            self.about["buffers"] = json!([{"byteLength": self.binary.len()}]);
            glb(&self.about, &self.binary)
        }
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
            about["images"] = json!(vec![json!({"bufferView": 0}); 4]);
            about["bufferViews"] = json!([{"byteLength": 24}]);
            glb(&about, &png(side))
        };
        assert_eq!(check(&with(2048)), Ok(()));
        for side in [8192, 1 << 31, u32::MAX] {
            let said = check(&with(side)).unwrap_err();
            assert!(said.contains("larger textures"), "{said}");
        }
    }
}

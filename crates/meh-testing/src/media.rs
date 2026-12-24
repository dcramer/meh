use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use serde_json::{Value, json};
use std::io::Cursor;

pub fn picture(width: u32, height: u32) -> DynamicImage {
    let half = width / 2;
    let one = |x, y: u32| match x < half {
        true => Rgb([200, 40, (y % 7) as u8]),
        false => Rgb([20, 90, 180]),
    };
    RgbImage::from_fn(width, height, one).into()
}

pub fn noise(width: u32, height: u32) -> DynamicImage {
    let mut last = 7u32;
    let mut next = || {
        last = last.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (last >> 24) as u8
    };
    RgbaImage::from_fn(width, height, |_, _| Rgba([next(), next(), next(), next()])).into()
}

pub fn file(picture: &DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(vec![]);
    picture.write_to(&mut bytes, format).unwrap();
    bytes.into_inner()
}

pub fn glb(about: &Value, binary: &[u8]) -> Vec<u8> {
    let mut about = about.to_string().into_bytes();
    about.resize(about.len().next_multiple_of(4), b' ');
    let long = |bytes: &[u8]| u32::try_from(bytes.len()).unwrap().to_le_bytes();
    let mut chunks = [&long(&about)[..], b"JSON", &about].concat();
    if !binary.is_empty() {
        chunks.extend([&long(binary)[..], b"BIN\0", binary].concat());
    }
    let whole = u32::try_from(12 + chunks.len()).unwrap();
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
        let its = json!({"bufferView": view, "componentType": holds, "count": count, "type": kind});
        all.push(its);
        all.len() - 1
    }

    pub fn coloured(&mut self, colour: [f32; 4]) {
        let surface = json!({"baseColorFactor": colour});
        self.about["materials"][0]["pbrMetallicRoughness"] = surface;
    }

    pub fn done(mut self) -> Vec<u8> {
        self.about["buffers"] = json!([{"byteLength": self.binary.len()}]);
        glb(&self.about, &self.binary)
    }
}

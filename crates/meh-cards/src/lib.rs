pub mod card_meta;
mod images;
mod model;
pub mod video;

pub use images::detect_image_mime;
use meh_proto::cards::Kind;
pub use model::{check, is_one};

#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    pub blur: Option<String>,
    pub preview: Preview,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Preview {
    Itself,
    Smaller { mime: String, bytes: Vec<u8> },
}

#[derive(Debug, thiserror::Error)]
pub enum CantMake {
    #[error("it's {0} megapixels")]
    TooManyPixels(u64),
    #[error("a side is {0} pixels")]
    TooLong(u32),
    #[error("it needs {0} MB of memory to open")]
    TooMuchMemory(u64),
    #[error("it isn't a picture that can be opened")]
    Unknown,
    #[error("the model can't be drawn: {0}")]
    Model(&'static str),
    #[error(transparent)]
    Png(#[from] png::DecodingError),
    #[error(transparent)]
    Image(#[from] image::ImageError),
}

pub fn make(mime: &str, bytes: &[u8]) -> Result<Made, CantMake> {
    match Kind::of_type(mime) {
        Kind::Picture => images::make(mime, bytes),
        Kind::Model => images::made_of(model::render_preview(bytes)?, None),
        _ => Err(CantMake::Unknown),
    }
}

pub fn compress_textures(mime: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    match Kind::of_type(mime) {
        Kind::Model => model::compress_textures(bytes),
        _ => None,
    }
}

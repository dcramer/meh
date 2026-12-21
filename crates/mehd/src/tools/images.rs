use crate::{
    desk::{Desk, parcels::Contents},
    problem::{self, Problem},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::ImageFormat;
use meh_proto::{
    content::{Block, Data},
    id::ThreadId,
};
use serde::Deserialize;

const MOST_BYTES: u64 = 20 * 1024 * 1024;
const SHOWN: [ImageFormat; 4] = [
    ImageFormat::Png,
    ImageFormat::Jpeg,
    ImageFormat::WebP,
    ImageFormat::Gif,
];

#[derive(Deserialize)]
pub struct Show {
    files: Vec<String>,
}

pub async fn shown(desk: &Desk, thread: ThreadId, show: &Show) -> problem::Result<Vec<Block>> {
    if show.files.is_empty() {
        return Err(Problem::usage("give at least one image"));
    }
    let mut all = vec![];
    for file in &show.files {
        all.push(image_in(desk.read_file(thread, file, MOST_BYTES).await?)?);
    }
    Ok(all)
}

fn image_in(Contents { name, bytes }: Contents) -> problem::Result<Block> {
    let format = image::guess_format(&bytes).ok();
    let format = format.filter(|format| SHOWN.contains(format));
    let not_one = || Problem::usage(format!("{name} isn't a PNG, JPEG, WebP or GIF"));
    Ok(Block::Image {
        mime: format.ok_or_else(not_one)?.to_mime_type().to_owned(),
        data: Data::Base64(STANDARD.encode(bytes)),
        name: Some(name.clone()),
        size: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_is_what_it_holds_whatever_its_called() {
        let read_as = |name: &str, bytes: &[u8]| {
            let (name, bytes) = (name.to_owned(), bytes.to_vec());
            image_in(Contents { name, bytes })
        };
        let gif = read_as("a.png", b"GIF89a\x01\x00\x01\x00").unwrap();
        assert!(matches!(gif, Block::Image { mime, .. } if mime == "image/gif"));
        for wrong in [&b"<svg/>"[..], b"BM\0\0\0\0", b""] {
            let why = read_as("a.png", wrong).unwrap_err().to_string();
            assert!(why.contains("a.png isn't a PNG"), "{why}");
        }
    }
}

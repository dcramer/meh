use crate::{
    desk::{Desk, parcels::Found},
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

pub fn shown(desk: &Desk, thread: ThreadId, show: &Show) -> problem::Result<Vec<Block>> {
    if show.files.is_empty() {
        return Err(Problem::usage("give at least one image"));
    }
    let found = desk.find_files(thread, &show.files)?;
    found.iter().map(read).collect()
}

fn read(Found { name, path }: &Found) -> problem::Result<Block> {
    let couldnt = |why| Problem::from(format!("couldn't read {name}: {why}"));
    let size = path.metadata().map_err(couldnt)?.len();
    if size > MOST_BYTES {
        return Err(Problem::usage(format!("{name} is over 20 MB")));
    }
    let bytes = std::fs::read(path).map_err(couldnt)?;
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
        let folder = meh_testing::Folder::new();
        let read_as = |name: &str, bytes: &[u8]| {
            let path = folder.join(name);
            std::fs::write(&path, bytes).unwrap();
            let name = name.to_owned();
            read(&Found { name, path })
        };
        let gif = read_as("a.png", b"GIF89a\x01\x00\x01\x00").unwrap();
        assert!(matches!(gif, Block::Image { mime, .. } if mime == "image/gif"));
        for wrong in [&b"<svg/>"[..], b"BM\0\0\0\0", b""] {
            let why = read_as("a.png", wrong).unwrap_err().to_string();
            assert!(why.contains("a.png isn't a PNG"), "{why}");
        }
    }
}

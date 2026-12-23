use crate::{
    desk::{Desk, parcels::Contents},
    media::model,
    problem::{self, Problem},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::ImageFormat;
use meh_proto::{
    content::{Block, Data, Looks, MODEL},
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
        return Err(Problem::usage("give at least one file"));
    }
    let mut all = vec![];
    for file in &show.files {
        all.push(block_of(desk.read_file(thread, file, MOST_BYTES).await?)?);
    }
    Ok(all)
}

fn block_of(file: Contents) -> problem::Result<Block> {
    match model::is_one(&file.bytes) {
        true => model_in(file),
        false => image_in(file),
    }
}

fn model_in(Contents { name, bytes }: Contents) -> problem::Result<Block> {
    model::check(&bytes).map_err(|why| Problem::usage(format!("{name} {why}")))?;
    Ok(Block::Resource {
        uri: format!("meh://shown/{name}"),
        mime: MODEL.to_owned(),
        data: Data::Base64(STANDARD.encode(bytes)),
        looks: Looks::default(),
    })
}

fn image_in(Contents { name, bytes }: Contents) -> problem::Result<Block> {
    let format = image::guess_format(&bytes).ok();
    let format = format.filter(|format| SHOWN.contains(format));
    let not_one = || Problem::usage(format!("{name} isn't a PNG, JPEG, WebP, GIF or .glb"));
    Ok(Block::Image {
        mime: format.ok_or_else(not_one)?.to_mime_type().to_owned(),
        data: Data::Base64(STANDARD.encode(bytes)),
        name: Some(name.clone()),
        looks: Looks::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::model::tests::{cube, glb};

    #[test]
    fn a_model_is_shown_as_a_file_that_older_apps_can_save() {
        let (name, bytes) = ("cube.glb".to_owned(), glb(&cube(), b""));
        let shown = block_of(Contents { name, bytes }).unwrap();
        let Block::Resource { uri, mime, .. } = shown else {
            panic!("{shown:?}");
        };
        assert_eq!((&*uri, &*mime), ("meh://shown/cube.glb", MODEL));
        let (name, bytes) = ("empty.glb".to_owned(), b"glTF".to_vec());
        let why = block_of(Contents { name, bytes }).unwrap_err().to_string();
        assert!(why.contains("empty.glb is damaged"), "{why}");
    }

    #[test]
    fn an_image_is_what_it_holds_whatever_its_called() {
        let read_as = |name: &str, bytes: &[u8]| {
            let (name, bytes) = (name.to_owned(), bytes.to_vec());
            block_of(Contents { name, bytes })
        };
        let gif = read_as("a.png", b"GIF89a\x01\x00\x01\x00").unwrap();
        assert!(matches!(gif, Block::Image { mime, .. } if mime == "image/gif"));
        for wrong in [&b"<svg/>"[..], b"BM\0\0\0\0", b""] {
            let why = read_as("a.png", wrong).unwrap_err().to_string();
            assert!(why.contains("a.png isn't a PNG"), "{why}");
        }
    }
}

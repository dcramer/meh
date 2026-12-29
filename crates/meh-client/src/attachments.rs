use crate::{blocks::decode, formatting};
use base64::prelude::*;
pub use meh_proto::content::PASTED;
use meh_proto::content::{Block, Data, Looks};

const MOST_BYTES: u64 = 20 * 1024 * 1024;
const LONGEST_NAME: usize = 40;

pub fn bytes(block: &Block) -> Option<(String, Vec<u8>)> {
    let data = match block {
        Block::Image { data, .. } | Block::Resource { data, .. } => data,
        _ => return None,
    };
    let bytes = match data {
        Data::Base64(data) => decode(data)?,
        Data::Text(text) => text.clone().into_bytes(),
        Data::Blob { .. } => return None,
    };
    Some((name(block), bytes))
}

pub fn failed(name: &str, why: &str) -> String {
    format!("Couldn't attach {name}: {why}")
}

pub fn fits(name: &str, bytes: u64) -> Result<(), String> {
    if bytes <= MOST_BYTES {
        return Ok(());
    }
    let why = format!("it's {}, and the limit is 20 MB", formatting::bytes(bytes));
    Err(failed(name, &why))
}

pub fn name(block: &Block) -> String {
    match block {
        Block::Image {
            name: Some(name), ..
        } => name.clone(),
        Block::Resource { uri, .. } => uri.rsplit('/').next().unwrap_or_default().to_owned(),
        _ => "attachment".to_owned(),
    }
}

fn ending(name: &str) -> String {
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    ending.to_lowercase()
}

pub fn picture(name: &str) -> Option<&'static str> {
    match &*ending(name) {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

pub fn block(name: &str, bytes: Vec<u8>) -> Block {
    let ending = ending(name);
    if let Some(mime) = picture(name) {
        return Block::Image {
            mime: mime.into(),
            data: Data::Base64(BASE64_STANDARD.encode(bytes)),
            name: Some(name.to_owned()),
            looks: Looks::default(),
        };
    }
    let (mime, data) = match String::from_utf8(bytes) {
        Ok(text) => {
            let mime = match &*ending {
                "html" | "htm" => "text/html",
                "md" => "text/markdown",
                "json" => "application/json",
                "csv" => "text/csv",
                _ => "text/plain",
            };
            (mime, Data::Text(text))
        }
        Err(bytes) => {
            let mime = match &*ending {
                "pdf" => "application/pdf",
                "mp4" | "m4v" => "video/mp4",
                "mov" => "video/quicktime",
                "webm" => "video/webm",
                _ => "application/octet-stream",
            };
            (mime, Data::Base64(BASE64_STANDARD.encode(bytes.as_bytes())))
        }
    };
    Block::Resource {
        uri: format!("file:///{name}"),
        mime: mime.into(),
        data,
        looks: Looks::default(),
        card: None,
    }
}

pub fn pointed(said: &str) -> Option<Block> {
    let (name, about) = said.split_once('\n').unwrap_or((said, said));
    let name = name.replace(['/', '.'], " ");
    let name: String = name.trim().chars().take(LONGEST_NAME).collect();
    (!name.is_empty()).then(|| block(&name, about.into()))
}

pub fn with_text(files: impl IntoIterator<Item = Block>, text: &str) -> Vec<Block> {
    let text = (!text.is_empty()).then(|| Block::text(text));
    files.into_iter().chain(text).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_the_same_after_it_went_back_to_the_composer() {
        let files: [(&str, &[u8]); 4] = [
            ("Photo.JPG", b"\xff\xd8\xff"),
            ("notes.md", b"# Notes"),
            ("report.pdf", b"%PDF\xff"),
            ("clip.mp4", b"\x00\x00\x00\x18ftyp\xff"),
        ];
        for (name, its) in files {
            let block = block(name, its.to_vec());
            assert_eq!(bytes(&block), Some((name.to_owned(), its.to_vec())));
        }
        let video = block("clip.mov", b"\x00\x00\x00\x14ftyp\xff".to_vec());
        assert!(matches!(video, Block::Resource { mime, .. } if mime == "video/quicktime"));
    }

    #[test]
    fn what_someone_pointed_at_is_attached_as_words_whatever_its_called() {
        let block = pointed("logo/dark.png\nThe <img> in the header").unwrap();
        assert_eq!(name(&block), "logo dark png");
        let its = b"The <img> in the header".to_vec();
        assert_eq!(bytes(&block), Some(("logo dark png".into(), its)));
        assert!(matches!(
            block,
            Block::Resource { mime, data: Data::Text(text), .. }
                if mime == "text/plain" && text == "The <img> in the header"
        ));
        assert_eq!(pointed(""), None);
    }

    #[test]
    fn what_is_too_big_says_so_by_name() {
        let why = fits("film.mov", MOST_BYTES + 1).unwrap_err();
        assert!(why.starts_with("Couldn't attach film.mov: it's "), "{why}");
        assert_eq!(fits("film.mov", MOST_BYTES), Ok(()));
    }
}

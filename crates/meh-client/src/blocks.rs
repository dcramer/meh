use crate::{
    copies::Copies,
    link::{Asked, Link},
};
use base64::{Engine as _, prelude::BASE64_STANDARD_NO_PAD};
use meh_proto::{
    content::{Block, Data},
    id::ThreadId,
};

pub fn decode(text: &str) -> Option<Vec<u8>> {
    let text: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '=')
        .collect();
    BASE64_STANDARD_NO_PAD.decode(text).ok()
}

pub fn reworded(content: &[Block], text: &str) -> Vec<Block> {
    let is_text = |block: &&Block| matches!(block, Block::Text { .. });
    let others = content.iter().filter(|block| !is_text(block)).cloned();
    let text = Some(text.trim()).filter(|text| !text.is_empty());
    others.chain(text.map(Block::text)).collect()
}

fn data(block: Block) -> Data {
    match block {
        Block::Image { data, .. } | Block::Audio { data, .. } | Block::Resource { data, .. } => {
            data
        }
        Block::App { html, .. } => html,
        Block::Text { text } => Data::Text(text),
        Block::Structured { value } => Data::Text(format!("{value:#}")),
        Block::ResourceLink { uri, .. } => Data::Text(uri),
    }
}

#[derive(Debug, PartialEq)]
pub enum Clip {
    Text(String),
    Picture { mime: String, bytes: Vec<u8> },
}

pub fn clip(block: &Block, bytes: Vec<u8>) -> Clip {
    match block {
        Block::Image { mime, .. } => Clip::Picture {
            mime: mime.clone(),
            bytes,
        },
        Block::Resource { mime, data, .. }
            if mime.starts_with("image/") && !matches!(data, Data::Text(_)) =>
        {
            Clip::Picture {
                mime: mime.clone(),
                bytes,
            }
        }
        _ => Clip::Text(String::from_utf8_lossy(&bytes).into_owned()),
    }
}

pub fn bytes(block: Block, copies: &Copies, link: &Link, thread: ThreadId) -> Asked<Vec<u8>> {
    let blob = match data(block) {
        Data::Text(text) => return link.ask(async { Ok(text.into_bytes()) }),
        Data::Base64(text) => {
            return link.ask(async move { Ok(decode(&text).unwrap_or_default()) });
        }
        Data::Blob { id, .. } => copies.blob(link, thread, id),
    };
    link.ask(async move { Ok(blob.await?.1) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn copied(block: Value) -> Clip {
        clip(&serde_json::from_value(block).unwrap(), b"hi".to_vec())
    }

    #[test]
    fn a_picture_is_copied_as_one_also_when_its_a_file() {
        let picture = || Clip::Picture {
            mime: "image/png".into(),
            bytes: b"hi".to_vec(),
        };
        let data = json!({"base64": "aGk="});
        let image = json!({"type": "image", "mime": "image/png", "data": data});
        assert_eq!(copied(image), picture());
        let file = json!({"type": "resource", "uri": "a.png", "mime": "image/png", "data": data});
        assert_eq!(copied(file), picture());
    }

    #[test]
    fn a_drawing_in_words_and_other_text_are_copied_as_text() {
        for mime in ["image/svg+xml", "text/plain"] {
            let data = json!({"text": "hi"});
            let file = json!({"type": "resource", "uri": "a", "mime": mime, "data": data});
            assert_eq!(copied(file), Clip::Text("hi".into()));
        }
    }
}

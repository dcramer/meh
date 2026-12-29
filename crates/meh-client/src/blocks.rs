use crate::{
    link::{Asked, Link},
    thread_cache::{Mark, ThreadCache, Which},
};
use base64::{Engine as _, prelude::BASE64_STANDARD_NO_PAD};
use meh_proto::{
    cards::Kind,
    content::{Block, Data, Looks, PASTED},
    id::ThreadId,
};

pub fn decode(text: &str) -> Option<Vec<u8>> {
    let text: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '=')
        .collect();
    BASE64_STANDARD_NO_PAD.decode(text).ok()
}

pub struct Whole {
    data: Data,
    mark: Option<Mark>,
}

impl Whole {
    fn of((_, data, looks): (&str, &Data, &Looks)) -> Self {
        Self {
            data: data.clone(),
            mark: looks.mark.as_deref().and_then(Mark::read),
        }
    }

    pub fn blob_id(&self) -> Option<meh_proto::id::BlobId> {
        match self.data {
            Data::Blob { id, .. } => Some(id),
            _ => None,
        }
    }
}

pub fn copied(block: &Block) -> Whole {
    let data = match block {
        Block::Image { data, looks, .. }
        | Block::Audio { data, looks, .. }
        | Block::Resource { data, looks, .. } => return Whole::of(("", data, looks)),
        Block::App { html, .. } => html.clone(),
        Block::Text { text } => Data::Text(text.clone()),
        Block::Structured { value } => Data::Text(format!("{value:#}")),
        Block::ResourceLink { uri, .. } => Data::Text(uri.clone()),
    };
    Whole { data, mark: None }
}

pub fn is_pasted(block: &Block) -> bool {
    match block {
        Block::Resource { uri, data, .. } => {
            data.is_words() && uri.strip_prefix("file:///") == Some(PASTED)
        }
        _ => false,
    }
}

pub fn saved(block: &Block) -> Option<Whole> {
    match (block.saved(), block) {
        (Some(file), _) => Some(Whole::of(file)),
        (None, Block::App { .. } | Block::ResourceLink { .. }) => None,
        (None, _) => Some(copied(block)),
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
            if Kind::of(block) == Kind::Picture && !data.is_words() =>
        {
            Clip::Picture {
                mime: mime.clone(),
                bytes,
            }
        }
        _ => Clip::Text(String::from_utf8_lossy(&bytes).into_owned()),
    }
}

pub fn bytes(whole: Whole, copies: &ThreadCache, link: &Link, thread: ThreadId) -> Asked<Vec<u8>> {
    let Whole { data, mark } = whole;
    let blob = match data {
        Data::Text(text) => return link.run(async { Ok(text.into_bytes()) }),
        Data::Base64(text) => {
            return link.run(async move { Ok(decode(&text).unwrap_or_default()) });
        }
        Data::Blob { id: blob, .. } => {
            let which = Which {
                thread,
                blob,
                mark,
                is_light: false,
            };
            copies.whole(link, which)
        }
    };
    link.run(async move { Ok(blob.await?.bytes) })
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
            let id = meh_proto::id::BlobId::made_at(1);
            for data in [
                json!({"text": "hi"}),
                json!({"blob": {"id": id, "bytes": 90_000, "text": true}}),
            ] {
                let file = json!({"type": "resource", "uri": "a", "mime": mime, "data": data});
                assert_eq!(copied(file), Clip::Text("hi".into()));
            }
        }
    }
}

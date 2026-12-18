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

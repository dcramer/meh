use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_proto::{
    content::{Block, Data, INLINE_LIMIT},
    id::BlobId,
};

#[derive(Clone, Debug, PartialEq)]
pub struct ExtractedBlob {
    pub id: BlobId,
    pub mime: String,
    pub bytes: Vec<u8>,
}

pub fn exceeds_inline_limit(data: &Data) -> bool {
    matches!(data, Data::Text(text) | Data::Base64(text) if text.len() > INLINE_LIMIT)
}

pub fn decode_inline(data: &Data) -> Option<Vec<u8>> {
    match data {
        Data::Text(text) => Some(text.clone().into_bytes()),
        Data::Base64(base64) => STANDARD.decode(base64).ok(),
        Data::Blob { .. } => None,
    }
}

pub fn extract(content: &mut [Block], at_ms: u64) -> Vec<ExtractedBlob> {
    let mut extracted = vec![];
    content.iter_mut().for_each(Block::gives_apart);
    for (mime, data) in content.iter_mut().flat_map(Block::data_mut) {
        if !exceeds_inline_limit(data) {
            continue;
        }
        let Some(bytes) = decode_inline(data) else {
            continue;
        };
        let text = matches!(data, Data::Text(_));
        let (id, mime) = (BlobId::made_at(at_ms), mime.to_owned());
        *data = Data::Blob {
            id,
            bytes: bytes.len() as u64,
            text,
        };
        extracted.push(ExtractedBlob { id, mime, bytes });
    }
    extracted
}

pub fn inline_blobs<E>(
    content: &mut [Block],
    mut read: impl FnMut(BlobId) -> Result<Option<Vec<u8>>, E>,
) -> Result<(), E> {
    for (_, data) in content.iter_mut().flat_map(Block::data_mut) {
        let Data::Blob { id, text, .. } = data else {
            continue;
        };
        if let Some(bytes) = read(*id)? {
            *data = encode_inline(&bytes, *text);
        }
    }
    Ok(())
}

fn encode_inline(bytes: &[u8], is_text: bool) -> Data {
    match is_text {
        true => Data::Text(String::from_utf8_lossy(bytes).into_owned()),
        false => Data::Base64(STANDARD.encode(bytes)),
    }
}

pub fn blob_ids(content: &[Block]) -> Vec<BlobId> {
    let mut content = content.to_vec();
    let all = content.iter_mut().flat_map(Block::data_mut);
    let id = |(_, data): (&str, &mut Data)| match data {
        Data::Blob { id, .. } => Some(*id),
        Data::Text(_) | Data::Base64(_) => None,
    };
    all.filter_map(id).collect()
}

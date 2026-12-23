use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_proto::{
    content::{Block, Data, INLINE_LIMIT},
    id::BlobId,
};

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub id: BlobId,
    pub mime: String,
    pub bytes: Vec<u8>,
}

pub fn is_big(data: &Data) -> bool {
    matches!(data, Data::Text(text) | Data::Base64(text) if text.len() > INLINE_LIMIT)
}

pub fn decoded(data: &Data) -> Option<Vec<u8>> {
    match data {
        Data::Text(text) => Some(text.clone().into_bytes()),
        Data::Base64(base64) => STANDARD.decode(base64).ok(),
        Data::Blob { .. } => None,
    }
}

pub fn lift(content: &mut [Block], at_ms: u64) -> Vec<File> {
    let mut files = vec![];
    content.iter_mut().for_each(Block::gives_apart);
    for (mime, data) in content.iter_mut().flat_map(Block::data_mut) {
        if !is_big(data) {
            continue;
        }
        let Some(bytes) = decoded(data) else {
            continue;
        };
        let text = matches!(data, Data::Text(_));
        let (id, mime) = (BlobId::made_at(at_ms), mime.to_owned());
        *data = Data::Blob {
            id,
            bytes: bytes.len() as u64,
            text,
        };
        files.push(File { id, mime, bytes });
    }
    files
}

pub fn put_back<E>(
    content: &mut [Block],
    mut read: impl FnMut(BlobId) -> Result<Option<Vec<u8>>, E>,
) -> Result<(), E> {
    for (_, data) in content.iter_mut().flat_map(Block::data_mut) {
        let Data::Blob { id, text, .. } = data else {
            continue;
        };
        if let Some(bytes) = read(*id)? {
            *data = whole(&bytes, *text);
        }
    }
    Ok(())
}

fn whole(bytes: &[u8], is_text: bool) -> Data {
    match is_text {
        true => Data::Text(String::from_utf8_lossy(bytes).into_owned()),
        false => Data::Base64(STANDARD.encode(bytes)),
    }
}

pub fn blobs(content: &[Block]) -> Vec<BlobId> {
    let mut content = content.to_vec();
    let all = content.iter_mut().flat_map(Block::data_mut);
    let id = |(_, data): (&str, &mut Data)| match data {
        Data::Blob { id, .. } => Some(*id),
        Data::Text(_) | Data::Base64(_) => None,
    };
    all.filter_map(id).collect()
}

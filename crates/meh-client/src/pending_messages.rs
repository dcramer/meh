use crate::{
    attachments,
    blocks::{decode, decoded_len},
    drafts::Attached,
    outbox::{Item, Outbox, Row},
};
use meh_link::api::Index;
use meh_proto::{
    content::{Block, Data},
    id::{BlobId, MessageId, ThreadId},
};
use std::{
    collections::BTreeMap,
    fs, io,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

#[derive(Clone)]
pub enum BlobSource {
    File {
        path: PathBuf,
        mime: String,
        slot: Arc<OnceLock<Arc<Vec<Block>>>>,
        index: usize,
    },
    Bytes {
        mime: String,
        bytes: Arc<[u8]>,
    },
    Base64 {
        mime: String,
        content: Arc<Vec<Block>>,
        index: usize,
        cached: Arc<OnceLock<Option<Arc<[u8]>>>>,
    },
    Text {
        mime: String,
        content: Arc<Vec<Block>>,
        index: usize,
    },
}

pub enum ReadBlob {
    Bytes(String, Vec<u8>),
    NotFound,
    Missing,
}

fn own_data(block: &Block) -> Option<&Data> {
    match block {
        Block::Image { data, .. } | Block::Audio { data, .. } | Block::Resource { data, .. } => {
            Some(data)
        }
        _ => None,
    }
}

fn read_block(block: &Block, mime: &str) -> ReadBlob {
    match own_data(block) {
        Some(Data::Base64(text)) => match decode(text) {
            Some(bytes) => ReadBlob::Bytes(mime.to_owned(), bytes),
            None => ReadBlob::Missing,
        },
        Some(Data::Text(text)) => ReadBlob::Bytes(mime.to_owned(), text.as_bytes().to_vec()),
        _ => ReadBlob::Missing,
    }
}

impl BlobSource {
    pub fn mime(&self) -> &str {
        match self {
            Self::File { mime, .. }
            | Self::Bytes { mime, .. }
            | Self::Base64 { mime, .. }
            | Self::Text { mime, .. } => mime,
        }
    }

    pub fn in_memory(&self) -> Option<(String, Vec<u8>)> {
        match self {
            Self::Bytes { mime, bytes } => Some((mime.clone(), bytes.to_vec())),
            _ => None,
        }
    }

    pub fn read(&self) -> ReadBlob {
        match self {
            Self::File {
                path,
                mime,
                slot,
                index,
            } => match fs::read(path) {
                Ok(bytes) => ReadBlob::Bytes(mime.clone(), bytes),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    if let Some(prepared) = slot.get()
                        && let Some(block) = prepared.get(*index)
                    {
                        return read_block(block, mime);
                    }
                    ReadBlob::NotFound
                }
                Err(_) => ReadBlob::Missing,
            },
            Self::Bytes { mime, bytes } => ReadBlob::Bytes(mime.clone(), bytes.to_vec()),
            Self::Base64 {
                mime,
                content,
                index,
                cached,
            } => {
                let bytes = cached.get_or_init(|| {
                    let block = content.get(*index)?;
                    let Some(Data::Base64(text)) = own_data(block) else {
                        return None;
                    };
                    decode(text).map(Arc::from)
                });
                match bytes {
                    Some(bytes) => ReadBlob::Bytes(mime.clone(), bytes.to_vec()),
                    None => ReadBlob::Missing,
                }
            }
            Self::Text {
                mime,
                content,
                index,
            } => {
                let Some(block) = content.get(*index) else {
                    return ReadBlob::Missing;
                };
                let Some(Data::Text(text)) = own_data(block) else {
                    return ReadBlob::Missing;
                };
                ReadBlob::Bytes(mime.clone(), text.as_bytes().to_vec())
            }
        }
    }
}

type Lifted = BTreeMap<BlobId, BlobSource>;

struct Message {
    version: u32,
    content: Vec<Block>,
    blob_ids: Vec<BlobId>,
    lifted: Lifted,
}

enum Source<'a> {
    Pending {
        files: &'a [Attached],
        content: &'a [Block],
        slot: Arc<OnceLock<Arc<Vec<Block>>>>,
    },
    Ready(Arc<Vec<Block>>),
}

fn source_of<'a>(
    thread: ThreadId,
    id: MessageId,
    outbox: &'a Outbox,
    index: &'a Index,
) -> Option<Source<'a>> {
    if let Some(unsent) = outbox.get(id) {
        if !unsent.pending_files().is_empty() {
            return Some(Source::Pending {
                files: unsent.pending_files(),
                content: unsent.content.as_slice(),
                slot: unsent.prepared_slot(),
            });
        }
        return Some(Source::Ready(Arc::clone(&unsent.content)));
    }
    index
        .held_messages
        .get(&thread)?
        .iter()
        .find(|msg| msg.id == id)
        .map(|msg| Source::Ready(Arc::new(msg.content.clone())))
}

#[cfg(test)]
pub(crate) fn content_of<'a>(
    thread: ThreadId,
    id: MessageId,
    outbox: &'a Outbox,
    index: &'a Index,
) -> Option<&'a [Block]> {
    outbox
        .get(id)
        .map(|unsent| unsent.content.as_slice())
        .or_else(|| {
            index
                .held_messages
                .get(&thread)?
                .iter()
                .find(|msg| msg.id == id)
                .map(|msg| msg.content.as_slice())
        })
}

#[derive(Default)]
pub struct Sending {
    thread: Option<ThreadId>,
    rows: Vec<Row>,
    messages: BTreeMap<MessageId, Message>,
}

impl Sending {
    pub fn update(
        &mut self,
        thread: ThreadId,
        rows: Vec<Row>,
        outbox: &Outbox,
        index: &Index,
    ) -> bool {
        if self.thread == Some(thread) && self.rows == rows {
            return false;
        }
        let mut before = std::mem::take(&mut self.messages);
        for row in &rows {
            let previous = before.remove(&row.id);
            if let Some(kept) = previous
                .as_ref()
                .filter(|message| message.version == row.version)
            {
                let _ = kept;
                self.messages.insert(row.id, previous.unwrap());
                continue;
            }
            let reused_ids = previous.map(|message| message.blob_ids).unwrap_or_default();
            let message = source_of(thread, row.id, outbox, index).map(|source| {
                let (content, blob_ids, lifted) = match source {
                    Source::Pending {
                        files,
                        content,
                        slot,
                    } => lift_pending(files, content, slot, &reused_ids, crate::now_ms()),
                    Source::Ready(content) => lift(content, &reused_ids, crate::now_ms()),
                };
                Message {
                    version: row.version,
                    content,
                    blob_ids,
                    lifted,
                }
            });
            self.messages
                .extend(message.map(|message| (row.id, message)));
        }
        (self.thread, self.rows) = (Some(thread), rows);
        true
    }

    pub fn items(&self, thread: ThreadId) -> Vec<Item<'_>> {
        let rows = self.rows.iter().filter(|_| self.thread == Some(thread));
        rows.filter_map(|row| {
            let content = &self.messages.get(&row.id)?.content;
            Some(Item { row, content })
        })
        .collect()
    }

    pub fn blob(&self, blob: BlobId) -> Option<BlobSource> {
        let mut messages = self.messages.values();
        messages.find_map(|message| message.lifted.get(&blob).cloned())
    }
}

fn next_id(reused: &[BlobId], slot: usize, now_ms: u64) -> BlobId {
    reused
        .get(slot)
        .copied()
        .unwrap_or_else(|| BlobId::made_at(now_ms))
}

fn lift_pending(
    files: &[Attached],
    text_blocks: &[Block],
    prepared_slot: Arc<OnceLock<Arc<Vec<Block>>>>,
    reused_ids: &[BlobId],
    now_ms: u64,
) -> (Vec<Block>, Vec<BlobId>, Lifted) {
    let mut lifted = BTreeMap::new();
    let mut blob_ids = Vec::with_capacity(files.len());
    let mut content = Vec::with_capacity(files.len() + text_blocks.len());
    for (slot, file) in files.iter().enumerate() {
        let id = next_id(reused_ids, slot, now_ms);
        let block = attachments::preview_block(&file.name, file.bytes(), file.size(), id);
        let mime = block
            .shown()
            .map(|(mime, _, _)| mime.to_owned())
            .unwrap_or_else(|| "application/octet-stream".into());
        let source = if let Some(path) = file.path() {
            BlobSource::File {
                path: path.to_path_buf(),
                mime,
                slot: Arc::clone(&prepared_slot),
                index: slot,
            }
        } else if let Some(bytes) = file.in_memory() {
            BlobSource::Bytes { mime, bytes }
        } else {
            BlobSource::Bytes {
                mime,
                bytes: Arc::from([]),
            }
        };
        blob_ids.push(id);
        lifted.insert(id, source);
        content.push(block);
    }
    content.extend(text_blocks.iter().cloned());
    (content, blob_ids, lifted)
}

fn lift(
    raw: Arc<Vec<Block>>,
    reused_ids: &[BlobId],
    now_ms: u64,
) -> (Vec<Block>, Vec<BlobId>, Lifted) {
    let mut lifted = BTreeMap::new();
    let mut blob_ids = Vec::new();
    let mut content = Vec::with_capacity(raw.len());
    let mut slot = 0usize;
    for (index, block) in raw.iter().enumerate() {
        let mut display = match block {
            Block::Image {
                mime,
                data: Data::Base64(text),
                name,
                looks,
            } => {
                let id = next_id(reused_ids, slot, now_ms);
                slot += 1;
                let bytes = decoded_len(text);
                blob_ids.push(id);
                lifted.insert(
                    id,
                    BlobSource::Base64 {
                        mime: mime.clone(),
                        content: Arc::clone(&raw),
                        index,
                        cached: Arc::new(OnceLock::new()),
                    },
                );
                Block::Image {
                    mime: mime.clone(),
                    data: Data::Blob {
                        id,
                        bytes,
                        text: false,
                    },
                    name: name.clone(),
                    looks: looks.clone(),
                }
            }
            Block::Audio {
                mime,
                data: Data::Base64(text),
                looks,
            } => {
                let id = next_id(reused_ids, slot, now_ms);
                slot += 1;
                let bytes = decoded_len(text);
                blob_ids.push(id);
                lifted.insert(
                    id,
                    BlobSource::Base64 {
                        mime: mime.clone(),
                        content: Arc::clone(&raw),
                        index,
                        cached: Arc::new(OnceLock::new()),
                    },
                );
                Block::Audio {
                    mime: mime.clone(),
                    data: Data::Blob {
                        id,
                        bytes,
                        text: false,
                    },
                    looks: looks.clone(),
                }
            }
            Block::Resource {
                uri,
                mime,
                data: Data::Base64(text),
                looks,
                card,
            } => {
                let id = next_id(reused_ids, slot, now_ms);
                slot += 1;
                let bytes = decoded_len(text);
                blob_ids.push(id);
                lifted.insert(
                    id,
                    BlobSource::Base64 {
                        mime: mime.clone(),
                        content: Arc::clone(&raw),
                        index,
                        cached: Arc::new(OnceLock::new()),
                    },
                );
                Block::Resource {
                    uri: uri.clone(),
                    mime: mime.clone(),
                    data: Data::Blob {
                        id,
                        bytes,
                        text: false,
                    },
                    looks: looks.clone(),
                    card: card.clone(),
                }
            }
            Block::Resource {
                uri,
                mime,
                data: Data::Text(text),
                looks,
                card,
            } => {
                let id = next_id(reused_ids, slot, now_ms);
                slot += 1;
                let bytes = text.len() as u64;
                blob_ids.push(id);
                lifted.insert(
                    id,
                    BlobSource::Text {
                        mime: mime.clone(),
                        content: Arc::clone(&raw),
                        index,
                    },
                );
                Block::Resource {
                    uri: uri.clone(),
                    mime: mime.clone(),
                    data: Data::Blob {
                        id,
                        bytes,
                        text: true,
                    },
                    looks: looks.clone(),
                    card: card.clone(),
                }
            }
            other => other.clone(),
        };
        if let Block::Resource { card: Some(_), .. } | Block::App { card: Some(_), .. } =
            &mut display
        {
            for part in display.media_mut() {
                let Data::Base64(text) = part.data else {
                    continue;
                };
                let Some(bytes) = decode(text) else {
                    continue;
                };
                let id = next_id(reused_ids, slot, now_ms);
                slot += 1;
                let len = bytes.len() as u64;
                *part.data = Data::Blob {
                    id,
                    bytes: len,
                    text: false,
                };
                blob_ids.push(id);
                lifted.insert(
                    id,
                    BlobSource::Bytes {
                        mime: part.mime.to_owned(),
                        bytes: Arc::from(bytes),
                    },
                );
            }
        }
        content.push(display);
    }
    (content, blob_ids, lifted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::HeldMessage;
    use meh_proto::content::Looks;

    #[test]
    fn content_of_finds_gateway_held_messages_from_other_devices() {
        let thread = ThreadId::made_at(1);
        let id = MessageId::made_at(2);
        let outbox = Outbox::memory();
        let mut index = Index::default();
        index.held_messages.insert(
            thread,
            vec![HeldMessage {
                id,
                thread,
                at_ms: 10,
                content: vec![Block::text("from phone")],
                seen: None,
                edits: Default::default(),
                not_sent: None,
                by: None,
                from: None,
                artifact: None,
                asked_by: None,
                why: None,
                saw: Default::default(),
                paused_there: Default::default(),
                is_reworded: false,
                was_an_answer: false,
                reply_to: None,
            }],
        );
        let found = content_of(thread, id, &outbox, &index).unwrap();
        assert_eq!(found, &[Block::text("from phone")]);
    }

    #[test]
    fn a_picture_on_its_way_is_served_from_here() {
        let picture = Block::Image {
            mime: "image/png".into(),
            data: Data::Base64("aGk=".into()),
            name: None,
            looks: Looks::default(),
        };
        let (content, blob_ids, lifted) =
            lift(Arc::new(vec![Block::text("Look"), picture]), &[], 1);
        assert_eq!(content[0], Block::text("Look"));
        let Block::Image {
            data: Data::Blob { id, bytes: 2, .. },
            ..
        } = &content[1]
        else {
            panic!("{content:?}");
        };
        assert_eq!(blob_ids, [*id]);
        match lifted[id].read() {
            ReadBlob::Bytes(mime, bytes) => {
                assert_eq!((mime, bytes), ("image/png".into(), b"hi".to_vec()))
            }
            _ => panic!("expected bytes"),
        }
    }

    #[test]
    fn a_text_file_on_its_way_is_lifted_with_stable_blob_id() {
        let resource = Block::Resource {
            uri: "file:///notes.md".into(),
            mime: "text/markdown".into(),
            data: Data::Text("# Hello".into()),
            looks: Looks::default(),
            card: None,
        };
        let kept = BlobId::made_at(42);
        let (content, blob_ids, lifted) = lift(Arc::new(vec![resource]), &[kept], 99);
        assert_eq!(blob_ids, [kept]);
        let Block::Resource {
            data:
                Data::Blob {
                    id,
                    bytes: 7,
                    text: true,
                },
            ..
        } = &content[0]
        else {
            panic!("{content:?}");
        };
        assert_eq!(*id, kept);
        match lifted[id].read() {
            ReadBlob::Bytes(mime, bytes) => {
                assert_eq!((mime, bytes), ("text/markdown".into(), b"# Hello".to_vec()))
            }
            _ => panic!("expected bytes"),
        }
    }

    #[test]
    fn a_resource_with_card_preview_serves_its_own_data_not_preview() {
        use meh_proto::content::{Card, File};

        let card = Box::new(Card {
            name: "Board".into(),
            preview: Some(File {
                mime: "image/png".into(),
                data: Data::Base64("cHJldmlldw==".into()),
                looks: Looks::default(),
            }),
            drawn: None,
            original: None,
        });
        let binary = Block::Resource {
            uri: "file:///doc.bin".into(),
            mime: "application/octet-stream".into(),
            data: Data::Base64("b3du".into()),
            looks: Looks::default(),
            card: Some(card.clone()),
        };
        let text = Block::Resource {
            uri: "file:///doc.txt".into(),
            mime: "text/plain".into(),
            data: Data::Text("own text".into()),
            looks: Looks::default(),
            card: Some(card),
        };
        let (content, _, lifted) = lift(Arc::new(vec![binary, text]), &[], 1);
        let Block::Resource {
            data: Data::Blob { id: bin_id, .. },
            ..
        } = &content[0]
        else {
            panic!();
        };
        let Block::Resource {
            data: Data::Blob { id: txt_id, .. },
            ..
        } = &content[1]
        else {
            panic!();
        };
        match lifted[bin_id].read() {
            ReadBlob::Bytes(mime, bytes) => {
                assert_eq!(
                    (mime, bytes),
                    ("application/octet-stream".into(), b"own".to_vec())
                )
            }
            _ => panic!("expected own binary bytes"),
        }
        match lifted[txt_id].read() {
            ReadBlob::Bytes(mime, bytes) => {
                assert_eq!((mime, bytes), ("text/plain".into(), b"own text".to_vec()))
            }
            _ => panic!("expected own text bytes"),
        }
    }

    #[test]
    fn pending_file_blob_serves_from_prepared_slot_after_draft_file_is_deleted() {
        let slot = Arc::new(OnceLock::new());
        let source = BlobSource::File {
            path: PathBuf::from("/nonexistent/drafts/files/deleted.png"),
            mime: "image/png".into(),
            slot: Arc::clone(&slot),
            index: 0,
        };
        assert!(matches!(source.read(), ReadBlob::NotFound));
        let prepared = attachments::prepare_block("shot.png", b"\x89PNGhi".to_vec()).0;
        let _ = slot.set(Arc::new(vec![prepared]));
        match source.read() {
            ReadBlob::Bytes(mime, bytes) => {
                assert_eq!((mime, bytes), ("image/png".into(), b"\x89PNGhi".to_vec()))
            }
            _ => panic!("expected fallback bytes from prepared slot"),
        }
    }
}

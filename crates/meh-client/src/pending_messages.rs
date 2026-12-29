use crate::{
    blocks::decode,
    outbox::{Item, Outbox, Row},
};
use meh_link::{api::Index, icons::sum_of};
use meh_proto::{
    content::{Block, Data, Size},
    id::{BlobId, MessageId, ThreadId},
};
use std::collections::BTreeMap;

type Lifted = BTreeMap<BlobId, (String, Vec<u8>)>;

struct Message {
    version: u32,
    content: Vec<Block>,
    lifted: Lifted,
}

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
            let kept = before.remove(&row.id);
            let kept = kept.filter(|message| message.version == row.version);
            let message = kept.or_else(|| {
                let content = content_of(thread, row.id, outbox, index)?;
                let (content, lifted) = lift(content, crate::now_ms());
                Some(Message {
                    version: row.version,
                    content,
                    lifted,
                })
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

    pub fn pictures(&self) -> impl Iterator<Item = (&str, &(String, Vec<u8>))> {
        let messages = self.messages.values();
        let blocks = messages.flat_map(|message| {
            message
                .content
                .iter()
                .map(move |block| (block, &message.lifted))
        });
        blocks.filter_map(|(block, lifted)| {
            let (_, Data::Blob { id, .. }, looks) = block.shown()? else {
                return None;
            };
            Some((looks.mark.as_deref()?, lifted.get(id)?))
        })
    }

    pub fn blob(&self, blob: BlobId) -> Option<&(String, Vec<u8>)> {
        let mut messages = self.messages.values();
        messages.find_map(|message| message.lifted.get(&blob))
    }
}

fn lift(content: &[Block], now_ms: u64) -> (Vec<Block>, Lifted) {
    let mut lifted = BTreeMap::new();
    let mut content = content.to_vec();
    for part in content.iter_mut().flat_map(Block::media_mut) {
        let Data::Base64(text) = part.data else {
            continue;
        };
        let Some(bytes) = decode(text) else {
            continue;
        };
        let id = BlobId::made_at(now_ms);
        let (size, mark) = (Size::of_image(&bytes), sum_of(&bytes));
        *part.data = Data::Blob {
            id,
            bytes: bytes.len() as u64,
            text: false,
        };
        lifted.insert(id, (part.mime.to_owned(), bytes));
        part.looks.size = part.looks.size.or(size);
        part.looks.mark = Some(mark);
    }
    (content, lifted)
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
                asked_by: None,
                why: None,
                saw: Default::default(),
                paused_there: Default::default(),
                is_reworded: false,
                was_an_answer: false,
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
        let (content, lifted) = lift(&[Block::text("Look"), picture], 1);
        assert_eq!(content[0], Block::text("Look"));
        let Block::Image {
            data: Data::Blob { id, bytes: 2, .. },
            ..
        } = &content[1]
        else {
            panic!("{content:?}");
        };
        assert_eq!(lifted[id], ("image/png".to_owned(), b"hi".to_vec()));
    }
}

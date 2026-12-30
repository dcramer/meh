use super::{Body, Id, NewItem, Result, Store, StoreError, put};
use meh_proto::{
    content::Block,
    event::{Event, EventKind, Sender},
    id::{MessageId, ThreadId},
};
use rusqlite::{Connection, OptionalExtension, params};

pub fn message(id: MessageId) -> String {
    format!("message:{id}")
}

pub fn follow(db: &Connection, thread: ThreadId, event: &Event) -> Result<()> {
    match &event.kind {
        EventKind::UserMessage {
            id,
            content,
            device,
            queued,
            from,
            artifact,
            reply_to,
        } => {
            let from_a_person =
                meh_proto::event::Author::of(*device, from.as_ref(), artifact.as_deref())
                    .is_a_person();
            let body = Body::Message {
                message: *id,
                content: content.clone(),
                from_a_person,
                from: from.clone(),
                artifact: artifact.clone(),
                queued: *queued,
                reply_to: reply_to.clone(),
            };
            let (id, starts) = (Id::Is(message(*id)), true);
            put(db, thread, &NewItem { id, body, starts }, Some(event.seq))?;
        }
        EventKind::MessageEdited { id, content } => edit(db, thread, *id, content)?,
        EventKind::MessageRemoved { id } => {
            place_of(db, thread, *id)?;
            db.execute(
                "UPDATE inbox SET state = 'withdrawn', body = NULL WHERE thread = ?1 AND id = ?2",
                [thread.to_string(), message(*id)],
            )?;
        }
        EventKind::MessageHeld { id, held } => {
            place_of(db, thread, *id)?;
            db.execute(
                "UPDATE inbox SET state = iif(?3, 'held', 'waiting') WHERE thread = ?1 AND id = ?2",
                params![thread.to_string(), message(*id), held],
            )?;
        }
        EventKind::MessageMoved { id, before } if *before != Some(*id) => {
            move_before(db, thread, *id, *before)?;
        }
        _ => {}
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplyAuthor {
    Agent,
    Person,
    Thread(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReplyTarget {
    pub seq: u64,
    pub author: ReplyAuthor,
    pub content: Vec<Block>,
}

fn strip_introduction(mut content: Vec<Block>, from: Option<&Sender>) -> Vec<Block> {
    let Some(sender) = from else {
        return content;
    };
    let Some(Block::Text { text }) = content.iter_mut().find(|b| matches!(b, Block::Text { .. }))
    else {
        return content;
    };
    let stripped = sender.strip_introduction(text);
    if stripped.len() != text.len() {
        *text = stripped.to_owned();
    }
    content
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Known {
    Never,
    TakenBack,
    Came,
}

impl Store {
    pub fn message(&self, thread: ThreadId, id: MessageId) -> Result<Known> {
        let its = [thread.to_string(), message(id)];
        let state = "SELECT state = 'withdrawn' FROM inbox WHERE thread = ?1 AND id = ?2";
        let is_taken_back = self.db.query_row(state, its, |row| row.get(0)).optional()?;
        Ok(match is_taken_back {
            None => Known::Never,
            Some(true) => Known::TakenBack,
            Some(false) => Known::Came,
        })
    }

    pub fn holds(&self, thread: ThreadId, id: MessageId) -> Result<bool> {
        let held = "SELECT EXISTS (
             SELECT 1 FROM inbox WHERE thread = ?1 AND id = ?2 AND state = 'held'
         )";
        let its = [thread.to_string(), message(id)];
        Ok(self.db.query_row(held, its, |row| row.get(0))?)
    }

    pub fn waits(&self, thread: ThreadId, id: MessageId) -> Result<bool> {
        let waiting = "SELECT EXISTS (
             SELECT 1 FROM inbox WHERE thread = ?1 AND id = ?2 AND state = 'waiting'
         )";
        let its = [thread.to_string(), message(id)];
        Ok(self.db.query_row(waiting, its, |row| row.get(0))?)
    }

    pub fn handover_of(&self, thread: ThreadId, id: MessageId) -> Result<Option<String>> {
        let handover = "SELECT handover FROM inbox
             WHERE thread = ?1 AND id = ?2 AND state = 'handed'";
        let its = [thread.to_string(), message(id)];
        let handover = self.db.query_row(handover, its, |row| row.get(0));
        Ok(handover.optional()?)
    }

    pub fn said(&self, thread: ThreadId, id: MessageId) -> Result<Option<Vec<Block>>> {
        let said = "SELECT body ->> '$.content' FROM events
             WHERE thread = ?1 AND body ->> '$.kind' IN ('user_message', 'message_edited')
             AND body ->> '$.id' = ?2 ORDER BY seq DESC LIMIT 1";
        let its = [thread.to_string(), id.to_string()];
        let content = self.db.query_row(said, its, |row| row.get::<_, String>(0));
        let content = content.optional()?;
        Ok(content.map(|its| serde_json::from_str(&its)).transpose()?)
    }

    pub fn reply_target(&self, thread: ThreadId, id: MessageId) -> Result<Option<ReplyTarget>> {
        let mut stmt = self.db.prepare(
            "SELECT seq, body FROM events
             WHERE thread = ?1
               AND body ->> '$.kind' IN ('agent_message', 'replied', 'user_message', 'message_edited', 'message_removed')
               AND body ->> '$.id' = ?2
             ORDER BY seq ASC",
        )?;
        let rows = stmt.query_map([thread.to_string(), id.to_string()], |row| {
            Ok((row.get::<_, i64>(0)? as u64, row.get::<_, String>(1)?))
        })?;
        let mut found: Option<ReplyTarget> = None;
        let mut sender: Option<Sender> = None;
        for row in rows {
            let (seq, body) = row?;
            let Ok(kind) = serde_json::from_str::<EventKind>(&body) else {
                continue;
            };
            match kind {
                EventKind::AgentMessage { content, .. } | EventKind::Replied { content, .. } => {
                    found = Some(ReplyTarget {
                        seq,
                        author: ReplyAuthor::Agent,
                        content,
                    });
                }
                EventKind::UserMessage {
                    content,
                    device,
                    from,
                    ..
                } => {
                    let author = match &from {
                        Some(from) => ReplyAuthor::Thread(from.title.clone()),
                        None if device.is_none() => ReplyAuthor::Thread(String::new()),
                        None => ReplyAuthor::Person,
                    };
                    let content = strip_introduction(content, from.as_ref());
                    sender = from;
                    found = Some(ReplyTarget {
                        seq,
                        author,
                        content,
                    });
                }
                EventKind::MessageEdited { content, .. } => {
                    if let Some(target) = &mut found {
                        target.content = strip_introduction(content, sender.as_ref());
                    }
                }
                EventKind::MessageRemoved { .. } => {
                    return Ok(None);
                }
                _ => {}
            }
        }
        Ok(found)
    }
}

pub fn take_back(db: &Connection, thread: ThreadId, id: MessageId) -> Result<()> {
    db.execute(
        "INSERT INTO inbox (thread, id, place, body, state, starts, doubtful)
         VALUES (?1, ?2, (SELECT coalesce(max(place), 0) + 1 FROM inbox WHERE thread = ?1),
                 NULL, 'withdrawn', 0, 0)",
        [thread.to_string(), message(id)],
    )?;
    Ok(())
}

fn place_of(db: &Connection, thread: ThreadId, id: MessageId) -> Result<i64> {
    let place = db
        .query_row(
            "SELECT place FROM inbox
             WHERE thread = ?1 AND id = ?2 AND state IN ('waiting', 'held') AND NOT doubtful",
            [thread.to_string(), message(id)],
            |row| row.get(0),
        )
        .optional()?;
    place.ok_or(StoreError::Taken)
}

fn edit(db: &Connection, thread: ThreadId, id: MessageId, content: &[Block]) -> Result<()> {
    place_of(db, thread, id)?;
    db.execute(
        "UPDATE inbox SET body = json_set(body, '$.content', json(?3))
         WHERE thread = ?1 AND id = ?2",
        params![
            thread.to_string(),
            message(id),
            serde_json::to_string(content)?
        ],
    )?;
    Ok(())
}

fn move_before(
    db: &Connection,
    thread: ThreadId,
    id: MessageId,
    before: Option<MessageId>,
) -> Result<()> {
    let own = thread.to_string();
    place_of(db, thread, id)?;
    let place = match before {
        Some(before) => {
            let place = place_of(db, thread, before)?;
            db.execute(
                "UPDATE inbox SET place = place + 1 WHERE thread = ?1 AND place >= ?2",
                params![own, place],
            )?;
            place
        }
        None => db.query_row(
            "SELECT max(place) + 1 FROM inbox WHERE thread = ?1",
            [&own],
            |row| row.get(0),
        )?,
    };
    db.execute(
        "UPDATE inbox SET place = ?3 WHERE thread = ?1 AND id = ?2",
        params![own, message(id), place],
    )?;
    Ok(())
}

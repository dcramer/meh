//! A worker's threads: their numbered events and what they add up to (GW5).
//!
//! This is the only place a thread's state changes. An event and the summary it
//! produces are written together, so a crash can't leave them disagreeing.

use crate::{trial, worktree::Worktree};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_link::shared::Setup;
use meh_proto::{
    content::{Block, Data, INLINE_LIMIT, Size},
    event::{Event, EventKind, Usage},
    id::{BlobId, ProjectId, ThreadId},
    thread::{ApplyError, Summary},
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::de::DeserializeOwned;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("no such thread")]
    NoThread,
    #[error("this thread's history was written by a newer mehd; update this one")]
    TooNew,
    #[error(transparent)]
    Apply(#[from] ApplyError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error("stored event can't be read: {0}")]
    Json(#[from] serde_json::Error),
}

type Result<T> = std::result::Result<T, StoreError>;

const SCHEMA: i64 = 1;

/// What only this worker needs to know about a thread. Never sent to apps.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Local {
    pub repo: PathBuf,
    pub worktree: Worktree,
    /// The agent's own ID for the conversation, once it has one.
    pub session: Option<String>,
    /// The last message handed to the agent. Later ones are still queued, so the
    /// queue is part of the log and survives a restart.
    pub delivered: u64,
    /// What still has to run in the worktree before the agent starts.
    #[serde(default)]
    pub setup: Option<Setup>,
    /// Given to the thread as `PORT`, so two dev servers don't collide.
    #[serde(default)]
    pub port: Option<u16>,
    /// The folder was cleaned up. The branch still has everything (C3).
    #[serde(default)]
    pub removed: bool,
    /// For the agent, with its next message (JS5).
    #[serde(default)]
    pub notes: Vec<String>,
    /// The latest from each app in the conversation, for the agent, with its next
    /// message (IA4).
    #[serde(default)]
    pub contexts: BTreeMap<String, String>,
    /// How much of each limit this thread has used, by window, as far as the
    /// readings around its turns can tell (US1).
    #[serde(default)]
    pub shares: BTreeMap<String, f64>,
    /// Somebody named it, or a model did. Until then its title is a stand-in.
    #[serde(default)]
    pub titled: bool,
    /// What starts its next turn when you haven't said anything: its limit reset, or
    /// its pull request needs work.
    #[serde(default)]
    pub nudge: Option<String>,
    /// How many times its pull request has woken it since you last spoke.
    #[serde(default)]
    pub wakes: u32,
}

pub struct Store {
    db: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::prepare(Connection::open(path)?, Some(path))
    }

    pub fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?, None)
    }

    fn prepare(db: Connection, path: Option<&Path>) -> Result<Self> {
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        // An event an app has seen must survive a power cut, or its number would
        // be used again for something else.
        db.pragma_update(None, "synchronous", "FULL")?;
        db.pragma_update(None, "foreign_keys", true)?;
        match db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))? {
            0 => db.execute_batch(&format!(
                "BEGIN;
                 CREATE TABLE threads (
                     id TEXT PRIMARY KEY,
                     project TEXT NOT NULL,
                     summary TEXT NOT NULL,
                     local TEXT NOT NULL
                 ) STRICT, WITHOUT ROWID;
                 CREATE INDEX threads_by_project ON threads (project);
                 CREATE TABLE events (
                     thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
                     seq INTEGER NOT NULL,
                     body TEXT NOT NULL,
                     PRIMARY KEY (thread, seq)
                 ) STRICT, WITHOUT ROWID;
                 CREATE TABLE blobs (
                     id TEXT PRIMARY KEY,
                     thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
                     mime TEXT NOT NULL,
                     bytes BLOB NOT NULL
                 ) STRICT;
                 CREATE INDEX blobs_by_thread ON blobs (thread);
                 CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)
                     STRICT, WITHOUT ROWID;
                 PRAGMA user_version = {SCHEMA};
                 COMMIT;"
            ))?,
            SCHEMA => {}
            _ => return Err(StoreError::TooNew),
        }
        let mut store = Self { db };
        store.lift_old(path)?;
        Ok(store)
    }

    /// Everything used to be kept inside its event, however big.
    fn lift_old(&mut self, path: Option<&Path>) -> Result<()> {
        const DONE: &str = "lifted";
        if self.setting::<bool>(DONE)? {
            return Ok(());
        }
        let used = "SELECT EXISTS (SELECT 1 FROM events)";
        if let Some(path) = path
            && self.db.query_row(used, [], |row| row.get(0))?
        {
            trial::back_up(&self.db, path)?;
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let big = {
            let mut query = tx.prepare("SELECT thread, seq FROM events WHERE length(body) > ?1")?;
            let rows = query.query_map([INLINE_LIMIT as i64], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        for (thread, seq) in big {
            let body: String = tx.query_row(
                "SELECT body FROM events WHERE thread = ?1 AND seq = ?2",
                params![thread, seq],
                |row| row.get(0),
            )?;
            // One from a newer mehd stays as it is.
            let (Ok(mut event), Ok(id)) = (serde_json::from_str::<Event>(&body), thread.parse())
            else {
                continue;
            };
            lift(&tx, id, &mut event)?;
            tx.execute(
                "UPDATE events SET body = ?3 WHERE thread = ?1 AND seq = ?2",
                params![thread, seq, serde_json::to_string(&event)?],
            )?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, 'true')",
            [DONE],
        )?;
        Ok(tx.commit()?)
    }

    /// Create a thread. `kind` must be [`EventKind::Created`].
    pub fn create(
        &mut self,
        thread: ThreadId,
        project: ProjectId,
        at_ms: u64,
        kind: EventKind,
        local: &Local,
    ) -> Result<(Event, Summary)> {
        let event = Event {
            seq: 1,
            at_ms,
            kind,
        };
        let summary = Summary::start(&event)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO threads (id, project, summary, local) VALUES (?1, ?2, ?3, ?4)",
            params![
                thread.to_string(),
                project.to_string(),
                serde_json::to_string(&summary)?,
                serde_json::to_string(local)?
            ],
        )?;
        insert_event(&tx, thread, &event)?;
        tx.commit()?;
        Ok((event, summary))
    }

    /// Add an event, giving it the thread's next number.
    pub fn append(
        &mut self,
        thread: ThreadId,
        at_ms: u64,
        kind: EventKind,
    ) -> Result<(Event, Summary)> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut summary = read_summary(&tx, thread)?.ok_or(StoreError::NoThread)?;
        let mut event = Event {
            seq: summary.seq + 1,
            at_ms,
            kind,
        };
        summary.apply(&event)?;
        measure(&mut event);
        lift(&tx, thread, &mut event)?;
        insert_event(&tx, thread, &event)?;
        tx.execute(
            "UPDATE threads SET summary = ?2 WHERE id = ?1",
            params![thread.to_string(), serde_json::to_string(&summary)?],
        )?;
        tx.commit()?;
        Ok((event, summary))
    }

    /// Everything after `after`, oldest first: how an app catches up (GW6).
    pub fn after(&self, thread: ThreadId, after: u64, limit: usize) -> Result<Vec<Event>> {
        if self.summary(thread)?.is_none() {
            return Err(StoreError::NoThread);
        }
        let mut query = self.db.prepare_cached(
            "SELECT body FROM events WHERE thread = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
        )?;
        let rows = query.query_map(
            params![thread.to_string(), after as i64, limit as i64],
            |row| row.get::<_, String>(0),
        )?;
        rows.map(|body| Ok(serde_json::from_str(&body?)?)).collect()
    }

    /// The last thing the agent said, or what it replied with if it did (RP2).
    pub fn last_message(&self, thread: ThreadId) -> Result<Option<String>> {
        let mut query = self.db.prepare_cached(
            "SELECT body FROM events
             WHERE thread = ?1 AND body ->> '$.kind' IN ('agent_message', 'replied')
             ORDER BY body ->> '$.kind' = 'replied' AND seq > coalesce((
                 SELECT max(seq) FROM events
                 WHERE thread = ?1 AND body ->> '$.kind' = 'turn_started'
             ), 0) DESC, seq DESC LIMIT 1",
        )?;
        let body = query
            .query_row([thread.to_string()], |row| row.get::<_, String>(0))
            .optional()?;
        let Some(body) = body else { return Ok(None) };
        let event: Event = serde_json::from_str(&body)?;
        let (EventKind::AgentMessage { content, .. } | EventKind::Replied { content, .. }) =
            event.kind
        else {
            return Ok(None);
        };
        let text = content.into_iter().filter_map(|block| match block {
            Block::Text { text } => Some(text),
            _ => None,
        });
        Ok(Some(text.collect::<Vec<_>>().join("\n")))
    }

    /// The last thing the agent asked.
    pub fn question(&self, thread: ThreadId) -> Result<Option<String>> {
        let mut query = self.db.prepare_cached(
            "SELECT body ->> '$.question' FROM events
             WHERE thread = ?1 AND body ->> '$.kind' = 'asked'
             ORDER BY seq DESC LIMIT 1",
        )?;
        Ok(query
            .query_row([thread.to_string()], |row| row.get(0))
            .optional()?)
    }

    /// When each turn ended, and what it used (US1).
    pub fn turns(&self, thread: ThreadId) -> Result<Vec<(u64, Usage)>> {
        let mut query = self.db.prepare_cached(
            "SELECT body FROM events
             WHERE thread = ?1 AND body ->> '$.kind' = 'turn_finished' ORDER BY seq",
        )?;
        let rows = query.query_map([thread.to_string()], |row| row.get::<_, String>(0))?;
        let mut turns = vec![];
        for body in rows {
            let event: Event = serde_json::from_str(&body?)?;
            if let EventKind::TurnFinished { usage, .. } = event.kind {
                turns.push((event.at_ms, usage));
            }
        }
        Ok(turns)
    }

    pub fn summary(&self, thread: ThreadId) -> Result<Option<Summary>> {
        read_summary(&self.db, thread)
    }

    /// Every thread on this worker.
    pub fn all(&self) -> Result<BTreeMap<ThreadId, (ProjectId, Summary)>> {
        let mut query = self
            .db
            .prepare_cached("SELECT id, project, summary FROM threads")?;
        let rows = query.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        rows.map(|row| {
            let (id, project, summary) = row?;
            let id = id.parse().map_err(|_| StoreError::NoThread)?;
            let project = project.parse().map_err(|_| StoreError::NoThread)?;
            Ok((id, (project, serde_json::from_str(&summary)?)))
        })
        .collect()
    }

    pub fn project(&self, thread: ThreadId) -> Result<ProjectId> {
        let id = thread.to_string();
        let row = |row: &rusqlite::Row<'_>| row.get::<_, String>(0);
        let project = self
            .db
            .query_row("SELECT project FROM threads WHERE id = ?1", [id], row)
            .optional()?;
        project
            .and_then(|id| id.parse().ok())
            .ok_or(StoreError::NoThread)
    }

    /// Something this worker keeps to itself, such as where its checkouts are.
    pub fn setting<T: DeserializeOwned + Default>(&self, key: &str) -> Result<T> {
        let row = |row: &rusqlite::Row<'_>| row.get::<_, String>(0);
        let value = self
            .db
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], row)
            .optional()?;
        Ok(value
            .map(|value| serde_json::from_str(&value))
            .transpose()?
            .unwrap_or_default())
    }

    pub fn set_setting(&self, key: &str, value: &impl serde::Serialize) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            [key, &serde_json::to_string(value)?],
        )?;
        Ok(())
    }

    pub fn local(&self, thread: ThreadId) -> Result<Local> {
        let body: Option<String> = self
            .db
            .query_row(
                "SELECT local FROM threads WHERE id = ?1",
                [thread.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(serde_json::from_str(&body.ok_or(StoreError::NoThread)?)?)
    }

    pub fn set_local(&self, thread: ThreadId, local: &Local) -> Result<()> {
        self.db.execute(
            "UPDATE threads SET local = ?2 WHERE id = ?1",
            params![thread.to_string(), serde_json::to_string(local)?],
        )?;
        Ok(())
    }

    /// Put back what [`lift`] took out, for an agent. It gets everything at once.
    pub fn whole(&self, thread: ThreadId, content: &mut [Block]) -> Result<()> {
        for (_, data) in content.iter_mut().filter_map(data) {
            let Data::Blob { id, text, .. } = data else {
                continue;
            };
            let Some((_, bytes)) = self.blob(*id, thread)? else {
                continue;
            };
            *data = if *text {
                Data::Text(String::from_utf8_lossy(&bytes).into_owned())
            } else {
                Data::Base64(STANDARD.encode(bytes))
            };
        }
        Ok(())
    }

    /// Asks for the thread too, so a token for one thread can't read another's.
    pub fn blob(&self, id: BlobId, thread: ThreadId) -> Result<Option<(String, Vec<u8>)>> {
        Ok(self
            .db
            .query_row(
                "SELECT mime, bytes FROM blobs WHERE id = ?1 AND thread = ?2",
                [id.to_string(), thread.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    /// Delete a thread and everything it holds.
    pub fn delete(&mut self, thread: ThreadId) -> Result<()> {
        match self
            .db
            .execute("DELETE FROM threads WHERE id = ?1", [thread.to_string()])?
        {
            0 => Err(StoreError::NoThread),
            _ => Ok(()),
        }
    }
}

/// What a block holds that can be big, and its type.
fn data(block: &mut Block) -> Option<(&str, &mut Data)> {
    match block {
        Block::Image { mime, data, .. }
        | Block::Audio { mime, data }
        | Block::Resource { mime, data, .. } => Some((mime, data)),
        Block::App { html, .. } => Some(("text/html", html)),
        Block::Text { .. } | Block::ResourceLink { .. } | Block::Structured { .. } => None,
    }
}

fn content(kind: &mut EventKind) -> &mut [Block] {
    match kind {
        EventKind::UserMessage { content, .. }
        | EventKind::MessageEdited { content, .. }
        | EventKind::AgentMessage { content, .. }
        | EventKind::Replied { content, .. }
        | EventKind::Shown { content, .. } => content,
        EventKind::Step(step) => &mut step.result,
        _ => &mut [],
    }
}

/// How big each picture is, while its bytes are still here (TR12).
fn measure(event: &mut Event) {
    for block in content(&mut event.kind) {
        if let Block::Image {
            data: Data::Base64(base64),
            size: size @ None,
            ..
        } = block
        {
            // A photo can hold a preview of itself before its size, but not a bigger one.
            let start = base64.len().min(400 * 1024) / 4 * 4;
            let bytes = STANDARD.decode(base64.get(..start).unwrap_or_default());
            *size = bytes.ok().and_then(|bytes| Size::of_image(&bytes));
        }
    }
}

/// Store what's too big to send with the event as a blob. Apps ask for one when it's
/// shown (TC5).
fn lift(db: &Connection, thread: ThreadId, event: &mut Event) -> Result<()> {
    let content = content(&mut event.kind);
    for (mime, data) in content.iter_mut().filter_map(data) {
        let (bytes, text) = match &*data {
            Data::Text(text) if text.len() > INLINE_LIMIT => (text.clone().into_bytes(), true),
            Data::Base64(base64) if base64.len() > INLINE_LIMIT => {
                let Ok(bytes) = STANDARD.decode(base64) else {
                    continue;
                };
                (bytes, false)
            }
            _ => continue,
        };
        let id = BlobId::new(event.at_ms);
        db.execute(
            "INSERT INTO blobs (id, thread, mime, bytes) VALUES (?1, ?2, ?3, ?4)",
            params![id.to_string(), thread.to_string(), mime, bytes],
        )?;
        *data = Data::Blob {
            id,
            bytes: bytes.len() as u64,
            text,
        };
    }
    Ok(())
}

fn insert_event(db: &Connection, thread: ThreadId, event: &Event) -> Result<()> {
    db.execute(
        "INSERT INTO events (thread, seq, body) VALUES (?1, ?2, ?3)",
        params![
            thread.to_string(),
            event.seq as i64,
            serde_json::to_string(event)?
        ],
    )?;
    Ok(())
}

fn read_summary(db: &Connection, thread: ThreadId) -> Result<Option<Summary>> {
    let body: Option<String> = db
        .query_row(
            "SELECT summary FROM threads WHERE id = ?1",
            [thread.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    Ok(body.map(|body| serde_json::from_str(&body)).transpose()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{
        event::{ModelChoice, TurnEnd},
        id::{MessageId, ProfileId},
        thread::Mark,
    };

    fn created() -> EventKind {
        EventKind::Created {
            title: "New thread".into(),
            profile: ProfileId::new(1),
            choice: ModelChoice {
                model: "opus".into(),
                effort: None,
            },
            parent: None,
        }
    }

    fn with_thread(store: &mut Store) -> (ThreadId, ProjectId) {
        let (thread, project) = (ThreadId::new(1), ProjectId::new(1));
        let worktree = Worktree {
            path: "/w".into(),
            branch: "meh/x".into(),
            base: "0".into(),
        };
        let local = Local {
            repo: "/r".into(),
            worktree,
            session: None,
            delivered: 0,
            ..Local::default()
        };
        store.create(thread, project, 1, created(), &local).unwrap();
        assert_eq!(store.local(thread).unwrap(), local);
        (thread, project)
    }

    fn seqs(events: &[Event]) -> Vec<u64> {
        events.iter().map(|e| e.seq).collect()
    }

    #[test]
    fn an_app_that_was_away_gets_exactly_what_it_missed() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        for n in 0..5 {
            store
                .append(
                    thread,
                    n,
                    EventKind::Note {
                        text: n.to_string(),
                    },
                )
                .unwrap();
        }
        assert_eq!(
            seqs(&store.after(thread, 0, 100).unwrap()),
            [1, 2, 3, 4, 5, 6]
        );
        assert_eq!(seqs(&store.after(thread, 4, 100).unwrap()), [5, 6]);
        assert_eq!(
            seqs(&store.after(thread, 0, 2).unwrap()),
            [1, 2],
            "a page at a time"
        );
        assert!(store.after(thread, 6, 100).unwrap().is_empty());
        assert!(matches!(
            store.after(ThreadId::new(2), 0, 1),
            Err(StoreError::NoThread)
        ));
    }

    #[test]
    fn a_rejected_event_leaves_nothing_behind() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        assert!(store.append(thread, 2, created()).is_err());
        assert_eq!(
            store
                .append(thread, 3, EventKind::TurnStarted)
                .unwrap()
                .0
                .seq,
            2
        );
    }

    #[test]
    fn numbering_and_state_continue_after_a_restart() {
        let dir = std::env::temp_dir().join(format!("meh-store-{}", ThreadId::new(1)));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("threads.db");
        let mut store = Store::open(&path).unwrap();
        let (thread, _) = with_thread(&mut store);
        store.append(thread, 2, EventKind::TurnStarted).unwrap();
        drop(store);

        let mut store = Store::open(&path).unwrap();
        assert_eq!(store.all().unwrap()[&thread].1.mark(), Mark::Running);
        let end = EventKind::TurnFinished {
            end: TurnEnd::Interrupted,
            usage: Usage::default(),
        };
        let (event, summary) = store.append(thread, 3, end).unwrap();
        assert_eq!((event.seq, summary.mark()), (3, Mark::Idle));
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn two_connections_never_share_a_number() {
        let dir = std::env::temp_dir().join(format!("meh-store-{}", ThreadId::new(1)));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("threads.db");
        let (thread, _) = with_thread(&mut Store::open(&path).unwrap());
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    let mut store = Store::open(&path).unwrap();
                    for _ in 0..25 {
                        store
                            .append(thread, 2, EventKind::Note { text: "x".into() })
                            .unwrap();
                    }
                });
            }
        });
        let all = Store::open(&path).unwrap().after(thread, 0, 1000).unwrap();
        assert_eq!(seqs(&all), (1..=101).collect::<Vec<_>>());
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn seen(picture: &[u8]) -> EventKind {
        EventKind::UserMessage {
            id: MessageId::new(1),
            content: vec![
                Block::Image {
                    mime: "image/png".into(),
                    data: Data::Base64(STANDARD.encode(picture)),
                    name: None,
                    size: None,
                },
                Block::text("x".repeat(20_000)),
            ],
            device: None,
            queued: false,
        }
    }

    fn content(event: &Event) -> &[Block] {
        match &event.kind {
            EventKind::UserMessage { content, .. } => content,
            kind => panic!("{kind:?}"),
        }
    }

    fn lifted(event: &Event) -> BlobId {
        match &content(event)[0] {
            Block::Image {
                data: Data::Blob { id, .. },
                ..
            } => *id,
            block => panic!("{block:?}"),
        }
    }

    #[test]
    fn whats_big_is_kept_apart_and_an_agent_still_gets_it_whole() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let big = [7; 20_000];
        let (event, _) = store.append(thread, 2, seen(&big)).unwrap();
        let blob = store.blob(lifted(&event), thread).unwrap();
        assert_eq!(blob, Some(("image/png".into(), big.to_vec())));
        // An app that catches up gets what one that was there got.
        assert_eq!(
            store.after(thread, 1, 10).unwrap(),
            std::slice::from_ref(&event)
        );

        let EventKind::UserMessage { content: sent, .. } = seen(&big) else {
            unreachable!()
        };
        let mut back = content(&event).to_vec();
        store.whole(thread, &mut back).unwrap();
        assert_eq!(back, sent);

        let small = seen(b"small");
        let (event, _) = store.append(thread, 3, small.clone()).unwrap();
        assert_eq!(event.kind, small, "small ones travel along");
    }

    #[test]
    fn a_picture_says_how_big_it_is_once_its_bytes_are_elsewhere() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x05\0\0\0\x03\x20".to_vec();
        png.resize(500_000, 7);
        let (event, _) = store.append(thread, 2, seen(&png)).unwrap();
        lifted(&event);
        let (width, height) = (1280, 800);
        let expected = Some(Size { width, height });
        assert!(matches!(&content(&event)[0], Block::Image { size, .. } if *size == expected));
    }

    #[test]
    fn a_reply_is_what_it_said_whatever_it_wrote_after() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let mut at = 1;
        let mut log = |kind| {
            at += 1;
            store.append(thread, at, kind).unwrap();
            store.last_message(thread).unwrap()
        };
        let id = MessageId::new(1);
        let say = |text: &str| EventKind::AgentMessage {
            id,
            content: vec![Block::text(text)],
        };
        let content = vec![Block::text("It's fixed.")];
        log(EventKind::TurnStarted);
        assert_eq!(log(say("Looking")).unwrap(), "Looking");
        let reply = EventKind::Replied { id, content };
        assert_eq!(log(reply).unwrap(), "It's fixed.");
        assert_eq!(log(say("Done.")).unwrap(), "It's fixed.");
        log(EventKind::TurnStarted);
        assert_eq!(log(say("Next")).unwrap(), "Next");
    }

    #[test]
    fn text_comes_back_as_text() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let log = |data| Block::Resource {
            uri: "file:///log".into(),
            mime: "application/x-log".into(),
            data,
        };
        let sent = vec![log(Data::Text("a line\n".repeat(4000)))];
        let shown = EventKind::Shown {
            content: sent.clone(),
            by: "show".into(),
        };
        let (event, _) = store.append(thread, 2, shown).unwrap();
        let EventKind::Shown { mut content, .. } = event.kind else {
            unreachable!()
        };
        assert!(serde_json::to_string(&content).unwrap().len() < 300);
        store.whole(thread, &mut content).unwrap();
        assert_eq!(content, sent);
    }

    #[test]
    fn old_threads_get_lighter_too() {
        let path = std::env::temp_dir().join(format!("meh-store-{:x}.db", rand::random::<u64>()));
        let mut store = Store::open(&path).unwrap();
        let (thread, _) = with_thread(&mut store);
        // As it was kept before.
        let old = Event {
            seq: 2,
            at_ms: 2,
            kind: seen(&[7; 20_000]),
        };
        insert_event(&store.db, thread, &old).unwrap();
        store.set_setting("lifted", &false).unwrap();
        drop(store);

        let store = Store::open(&path).unwrap();
        let event = store.after(thread, 1, 10).unwrap().remove(0);
        assert!(store.blob(lifted(&event), thread).unwrap().is_some());
        drop(store);
        // Once is enough.
        let store = Store::open(&path).unwrap();
        assert_eq!(store.after(thread, 1, 10).unwrap(), [event]);
        drop(store);
        for ending in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ending}", path.display()));
        }
    }

    #[test]
    fn deleting_takes_events_and_blobs_with_it() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let (event, _) = store.append(thread, 2, seen(&[0; 20_000])).unwrap();
        let blob = lifted(&event);
        assert_eq!(
            store.blob(blob, ThreadId::new(9)).unwrap(),
            None,
            "another thread's blob"
        );
        assert!(store.blob(blob, thread).unwrap().is_some());
        store.delete(thread).unwrap();
        assert_eq!(store.blob(blob, thread).unwrap(), None);
        assert!(matches!(store.delete(thread), Err(StoreError::NoThread)));
    }
}

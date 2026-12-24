use super::{FILE, Output, Result as Outcome, WAITS, packing::what_stays};
use crate::{
    log_error,
    store::{Result, Store, StoreError, read_summary},
};
use meh_proto::{
    id::{BlobId, ThreadId},
    thread::Summary,
};
use meh_thread::{Due, makes_room, may_let_go, may_make_room};
use rusqlite::{
    CachedStatement, Connection, OpenFlags, OptionalExtension, TransactionBehavior, params,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Instant,
};

const WITH_ITS_MESSAGE: i64 = -1;
const MAKES_ROOM: &str = "makes_room";

const MOST_STEPS: usize = 200;
const MOST_FILES: usize = 10;
const MOST_BYTES: i64 = 2 * 1024 * 1024;

#[derive(Default)]
pub struct LettingGo {
    pub(super) looked: Option<Instant>,
    due: Due,
    threads: Vec<ThreadId>,
    pub(super) cant_be_forgotten: BTreeSet<ThreadId>,
}

#[derive(Debug, Default)]
pub struct Part {
    steps: Vec<u64>,
    files: Vec<BlobId>,
    may_be_words: Vec<BlobId>,
}

impl Part {
    pub fn is_nothing(&self) -> bool {
        self.steps.is_empty() && self.files.is_empty()
    }
}

fn sizes(db: &Connection, after: i64) -> Outcome<BTreeMap<ThreadId, u64>> {
    let mut query = db.prepare_cached(
        "SELECT thread, sum(bytes) FROM (
             SELECT thread, length(packed) AS bytes FROM printed
             UNION ALL SELECT thread, length(bytes) FROM files WHERE seq > ?1
         ) GROUP BY thread",
    )?;
    let sizes = query.query_map([after], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    let sizes = sizes.collect::<rusqlite::Result<Vec<_>>>()?;
    let sizes = sizes.into_iter();
    let read = |(thread, bytes): (String, i64)| Some((thread.parse().ok()?, bytes.cast_unsigned()));
    Ok(sizes.filter_map(read).collect())
}

pub fn sizes_in(home: &Path) -> Outcome<BTreeMap<ThreadId, u64>> {
    let as_it_is = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(home.join(FILE), as_it_is)?;
    db.busy_timeout(WAITS)?;
    db.pragma_update(None, "query_only", true)?;
    sizes(&db, WITH_ITS_MESSAGE - 1)
}

impl Output {
    pub fn has_any(&self, thread: ThreadId) -> Outcome<bool> {
        let mut query = self.db()?.prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM printed WHERE thread = ?1)
                 OR EXISTS (SELECT 1 FROM files WHERE thread = ?1 AND seq > ?2)",
        )?;
        let its = params![thread.to_string(), WITH_ITS_MESSAGE];
        Ok(query.query_row(its, |row| row.get(0))?)
    }

    pub fn some_of(&self, thread: ThreadId, but: Option<&BTreeSet<BlobId>>) -> Outcome<Part> {
        let (db, thread) = (self.db()?, thread.to_string());
        let mut room = MOST_BYTES;
        let mut fits = |size: i64| {
            let had_room = room > 0;
            room -= size;
            had_room
        };
        let mut part = Part::default();
        let mut steps = db.prepare_cached(
            "SELECT seq, length(packed) FROM printed WHERE thread = ?1 ORDER BY seq",
        )?;
        let mut rows = steps.query([&thread])?;
        while part.steps.len() < MOST_STEPS
            && let Some(row) = rows.next()?
            && fits(row.get(1)?)
        {
            part.steps.push(row.get::<_, i64>(0)?.cast_unsigned());
        }
        let mut files = db.prepare_cached(
            "SELECT id, length(bytes), mime FROM files
             WHERE thread = ?1 AND seq >= ?2 ORDER BY seq, rowid",
        )?;
        let from = WITH_ITS_MESSAGE + i64::from(but.is_some());
        let mut rows = files.query(params![thread, from])?;
        while part.files.len() < MOST_FILES
            && let Some(row) = rows.next()?
        {
            let Ok(id) = row.get::<_, String>(0)?.parse() else {
                continue;
            };
            if but.is_some_and(|but| but.contains(&id)) {
                continue;
            }
            if !fits(row.get(1)?) {
                break;
            }
            if !row.get::<_, String>(2)?.starts_with("image/") {
                part.may_be_words.push(id);
            }
            part.files.push(id);
        }
        Ok(part)
    }

    fn commands_of(&self, thread: ThreadId, steps: &[u64]) -> Outcome<Vec<(u64, Vec<u8>)>> {
        let mut printed = self
            .db()?
            .prepare_cached("SELECT packed FROM printed WHERE thread = ?1 AND seq = ?2")?;
        let mut commands = vec![];
        for seq in steps {
            let its = params![thread.to_string(), seq.cast_signed()];
            let packed = printed.query_row(its, |row| row.get::<_, Vec<u8>>(0));
            let Some(packed) = packed.optional()? else {
                continue;
            };
            let stays = log_error("couldn't read a command to keep it", what_stays(&packed));
            commands.extend(stays.flatten().map(|command| (*seq, command)));
        }
        Ok(commands)
    }

    pub fn forget_some(&self, thread: ThreadId, part: &Part) -> Outcome<()> {
        self.change(|tx| {
            let thread = thread.to_string();
            let mut step =
                tx.prepare_cached("DELETE FROM printed WHERE thread = ?1 AND seq = ?2")?;
            for seq in &part.steps {
                step.execute(params![thread, seq.cast_signed()])?;
            }
            let mut file = tx.prepare_cached("DELETE FROM files WHERE thread = ?1 AND id = ?2")?;
            for id in &part.files {
                file.execute([&thread, &id.to_string()])?;
            }
            Ok(())
        })
    }

    fn stays_with_its_message(&self, thread: ThreadId, files: &BTreeSet<BlobId>) -> Outcome<()> {
        self.change(|tx| {
            let mut stays =
                tx.prepare_cached("UPDATE files SET seq = ?3 WHERE thread = ?1 AND id = ?2")?;
            for id in files {
                stays.execute(params![
                    thread.to_string(),
                    id.to_string(),
                    WITH_ITS_MESSAGE
                ])?;
            }
            Ok(())
        })
    }
}

impl Store {
    pub fn next_to_let_go(&mut self, now_ms: u64, at: Instant) -> Result<Option<ThreadId>> {
        if !self.is_settled {
            return Ok(None);
        }
        let looked = self.letting_go.looked;
        let looks = looked.is_none_or(|last| at.saturating_duration_since(last) >= Due::STAYS_FOR);
        if self.letting_go.threads.is_empty() && looks {
            let threads = self.reads().all()?;
            let makes_room = self.plan_room(now_ms)?;
            let all = threads
                .iter()
                .map(|(thread, (_, summary))| (*thread, summary));
            let stays_ms = self.advanced()?.archived_stays_ms();
            let mut due = self.letting_go.due.look(all, stays_ms, now_ms, at);
            due.retain(|thread| !makes_room.contains(thread));
            due.splice(0..0, makes_room.into_iter().rev());
            due.retain(|thread| {
                let any = self.output.has_any(*thread);
                log_error("couldn't look for what a thread printed", any) == Some(true)
            });
            self.letting_go.looked = Some(at);
            self.letting_go.threads = due;
        }
        Ok(self.letting_go.threads.last().copied())
    }

    fn plan_room(&mut self, now_ms: u64) -> Result<Vec<ThreadId>> {
        let most = self.advanced()?.archived_bytes;
        let mut begun: Vec<ThreadId> = self.setting(MAKES_ROOM)?;
        if most.is_none() && begun.is_empty() {
            return Ok(begun);
        }
        let sizes = log_error(
            "couldn't measure what threads printed",
            self.output.db().and_then(|db| sizes(db, WITH_ITS_MESSAGE)),
        );
        let Some(sizes) = sizes else {
            return Ok(vec![]);
        };
        let threads = self.reads().all()?;
        let size = |thread: &ThreadId| sizes.get(thread).copied().unwrap_or(0);
        begun.retain(|thread| {
            let its = threads.get(thread);
            size(thread) > 0 && its.is_some_and(|(_, summary)| may_make_room(summary, now_ms))
        });
        let others = threads.iter().filter(|(thread, _)| !begun.contains(thread));
        let others = others.map(|(thread, (_, summary))| (*thread, summary, size(thread)));
        let more = most.map(|most| makes_room(others, most, now_ms));
        begun.extend(more.into_iter().flatten());
        self.set_setting(MAKES_ROOM, &begun)?;
        Ok(begun)
    }

    pub fn threads_that_make_room(&self) -> Result<BTreeSet<ThreadId>> {
        self.setting(MAKES_ROOM)
    }

    pub fn may_go(&self, thread: ThreadId, summary: &Summary, now_ms: u64) -> Result<bool> {
        let stays_ms = self.advanced()?.archived_stays_ms();
        let is_over = may_let_go(summary, stays_ms, now_ms);
        Ok(is_over
            || (may_make_room(summary, now_ms) && self.threads_that_make_room()?.contains(&thread)))
    }

    pub fn has_let_go(&mut self, thread: ThreadId) {
        self.letting_go.threads.retain(|its| *its != thread);
    }

    pub fn let_go_of_some(&mut self, thread: ThreadId, now_ms: u64) -> Result<bool> {
        let summary = read_summary(&self.db, thread)?.ok_or(StoreError::NoThread)?;
        if !self.is_settled || !self.may_go(thread, &summary, now_ms)? {
            return Ok(false);
        }
        let not_heard = self.files_not_heard(thread)?;
        let part = self.output.some_of(thread, Some(&not_heard));
        let mut part = part.map_err(StoreError::Output)?;
        if part.is_nothing() {
            return Ok(false);
        }
        if !part.may_be_words.is_empty() {
            let mut words = self.files_said(thread)?;
            words.retain(|id| part.may_be_words.contains(id));
            let stays = self.output.stays_with_its_message(thread, &words);
            stays.map_err(StoreError::Output)?;
            part.files.retain(|id| !words.contains(id));
        }
        let commands = self.output.commands_of(thread, &part.steps);
        self.keep_commands(thread, &commands.map_err(StoreError::Output)?)?;
        self.output
            .forget_some(thread, &part)
            .map_err(StoreError::Output)?;
        Ok(true)
    }

    fn files_not_heard(&self, thread: ThreadId) -> Result<BTreeSet<BlobId>> {
        let mut query = self.db.prepare_cached(
            "SELECT its.value FROM inbox, json_tree(
                 iif(json_valid(inbox.body), inbox.body, 'null')
             ) AS its
             WHERE inbox.thread = ?1 AND inbox.body IS NOT NULL
                 AND its.key = 'id' AND its.type = 'text'",
        )?;
        ids(&mut query, thread)
    }

    fn keep_commands(&mut self, thread: ThreadId, commands: &[(u64, Vec<u8>)]) -> Result<()> {
        if commands.is_empty() {
            return Ok(());
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (seq, packed) in commands {
            tx.prepare_cached(
                "INSERT OR REPLACE INTO commands (thread, seq, packed) VALUES (?1, ?2, ?3)",
            )?
            .execute(params![thread.to_string(), seq.cast_signed(), packed])?;
        }
        Ok(tx.commit()?)
    }

    fn files_said(&self, thread: ThreadId) -> Result<BTreeSet<BlobId>> {
        let mut query = self.db.prepare_cached(
            "SELECT its.value FROM events, json_tree(events.body, '$.content') AS its
             WHERE events.thread = ?1 AND events.body ->> '$.kind' IN (
                 'user_message', 'message_edited', 'agent_message', 'replied'
             ) AND its.key = 'id' AND its.type = 'text'",
        )?;
        ids(&mut query, thread)
    }
}

pub fn makes_no_room(db: &Connection, thread: ThreadId) -> Result<()> {
    db.prepare_cached(
        "UPDATE settings SET value = (
             SELECT json_group_array(value) FROM json_each(settings.value) WHERE value <> ?2
         ) WHERE key = ?1",
    )?
    .execute(params![MAKES_ROOM, thread.to_string()])?;
    Ok(())
}

fn ids(query: &mut CachedStatement, thread: ThreadId) -> Result<BTreeSet<BlobId>> {
    let ids = query.query_map([thread.to_string()], |row| row.get::<_, String>(0))?;
    let ids = ids.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ids.iter().filter_map(|id| id.parse().ok()).collect())
}

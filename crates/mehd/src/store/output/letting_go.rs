use super::{Output, Result as Outcome};
use crate::{
    log_error,
    store::{APART, Result, Store, StoreError, read_summary, search},
};
use meh_proto::id::{BlobId, ThreadId};
use meh_thread::may_let_go;
use rusqlite::{CachedStatement, OptionalExtension, TransactionBehavior, params};
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

const LETS_GO: bool = false;
const WITH_ITS_MESSAGE: i64 = -1;
const LOOKS_AGAIN_AFTER: Duration = Duration::from_secs(60 * 60);

const MOST_STEPS: usize = 200;
const MOST_FILES: usize = 10;
const MOST_BYTES: i64 = 2 * 1024 * 1024;

pub struct LettingGo {
    is_on: bool,
    looked: Option<Instant>,
    threads: Vec<ThreadId>,
}

impl Default for LettingGo {
    fn default() -> Self {
        Self {
            is_on: LETS_GO,
            looked: None,
            threads: vec![],
        }
    }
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
    #[cfg(test)]
    pub fn lets_go(&mut self) {
        self.letting_go = LettingGo {
            is_on: true,
            ..LettingGo::default()
        };
    }

    pub fn next_to_let_go(&mut self, now_ms: u64) -> Result<Option<ThreadId>> {
        if !self.letting_go.is_on || !self.is_settled {
            return Ok(None);
        }
        let looked = self.letting_go.looked;
        let looks = looked.is_none_or(|at| at.elapsed() >= LOOKS_AGAIN_AFTER);
        if self.letting_go.threads.is_empty() && looks {
            self.letting_go.looked = Some(Instant::now());
            for (thread, (_, summary)) in self.all()? {
                let has_any = || {
                    let any = self.output.has_any(thread);
                    log_error("couldn't look for what a thread printed", any)
                };
                if may_let_go(&summary, now_ms) && has_any() == Some(true) {
                    self.letting_go.threads.push(thread);
                }
            }
        }
        Ok(self.letting_go.threads.last().copied())
    }

    pub fn has_let_go(&mut self, thread: ThreadId) {
        self.letting_go.threads.retain(|its| *its != thread);
    }

    pub fn let_go_of_some(&mut self, thread: ThreadId, now_ms: u64) -> Result<bool> {
        let summary = read_summary(&self.db, thread)?.ok_or(StoreError::NoThread)?;
        let may = self.letting_go.is_on && self.is_settled && may_let_go(&summary, now_ms);
        if !may {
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
        self.find_only_what_stays(thread, &part.steps)?;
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

    fn files_said(&self, thread: ThreadId) -> Result<BTreeSet<BlobId>> {
        let mut query = self.db.prepare_cached(
            "SELECT its.value FROM events, json_tree(events.body, '$.content') AS its
             WHERE events.thread = ?1 AND events.body ->> '$.kind' IN (
                 'user_message', 'message_edited', 'agent_message', 'replied'
             ) AND its.key = 'id' AND its.type = 'text'",
        )?;
        ids(&mut query, thread)
    }

    fn find_only_what_stays(&mut self, thread: ThreadId, steps: &[u64]) -> Result<()> {
        let (Some(first), Some(last)) = (steps.first(), steps.last()) else {
            return Ok(());
        };
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (line, seq) in search::long_lines(&tx, thread, *first..=*last)? {
            let is_apart = format!(
                "SELECT body FROM events
                 WHERE thread = ?1 AND seq = ?2 AND body ->> '$.{APART}'"
            );
            let its = params![thread.to_string(), seq.cast_signed()];
            let body = tx.query_row(&is_apart, its, |row| row.get::<_, String>(0));
            if let Some(body) = body.optional()?.filter(|_| steps.contains(&seq)) {
                search::note_again(&tx, line, &serde_json::from_str(&body)?)?;
            }
        }
        Ok(tx.commit()?)
    }
}

fn ids(query: &mut CachedStatement, thread: ThreadId) -> Result<BTreeSet<BlobId>> {
    let ids = query.query_map([thread.to_string()], |row| row.get::<_, String>(0))?;
    let ids = ids.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ids.iter().filter_map(|id| id.parse().ok()).collect())
}

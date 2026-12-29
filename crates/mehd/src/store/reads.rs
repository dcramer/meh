use super::{
    QUERIES_KEPT_READY, Result, SavedOutcome, StoreError, WAITS, exists, read_local, search::Marks,
};
use crate::habitat::{LivesIn, Worktree, sandbox::Lodgers};
use meh_daemon_common::blocking_mutex::BlockingMutex;
use meh_proto::{
    event::{Event, EventKind, Usage},
    id::{ProjectId, ThreadId},
    step_summary::summarize_steps,
    thread::Summary,
};
use rusqlite::{Connection, params};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
pub struct Reads<'a> {
    pub(super) db: &'a Connection,
    pub(super) marks: &'a Marks,
}

pub struct Reader {
    db: Connection,
    marks: Marks,
}

impl Reader {
    pub(super) fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(WAITS)?;
        db.set_prepared_statement_cache_capacity(QUERIES_KEPT_READY);
        db.pragma_update(None, "query_only", true)?;
        Ok(Self {
            db,
            marks: Marks::default(),
        })
    }

    pub fn reads(&self) -> Reads<'_> {
        Reads {
            db: &self.db,
            marks: &self.marks,
        }
    }
}

impl Reads<'_> {
    pub fn after(&self, thread: ThreadId, after: u64, limit: usize) -> Result<Vec<Event>> {
        let _at_one_moment = self.db.unchecked_transaction()?;
        if !exists(self.db, thread)? {
            return Err(StoreError::NoThread);
        }
        let mut query = self.db.prepare_cached(
            "SELECT body FROM events WHERE thread = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
        )?;
        let rows = query.query_map(
            params![thread.to_string(), after as i64, limit as i64],
            |row| row.get::<_, String>(0),
        )?;
        let events = rows.map(|body| Ok(serde_json::from_str(&body?)?));
        Ok(summarize_steps(events.collect::<Result<_>>()?))
    }

    pub fn turns_that_finished(&self, thread: ThreadId) -> Result<usize> {
        let mut query = self.db.prepare_cached(
            "SELECT count(*) FROM turns
             JOIN events ON events.thread = turns.thread AND events.seq = turns.last
             WHERE turns.thread = ?1 AND events.body ->> '$.outcome' = 'finished'",
        )?;
        let count = query.query_row([thread.to_string()], |row| row.get::<_, i64>(0))?;
        Ok(count as usize)
    }

    pub fn turns(&self, thread: ThreadId) -> Result<Vec<(u64, Usage)>> {
        let mut query = self.db.prepare_cached(
            "SELECT events.body FROM turns
             JOIN events ON events.thread = turns.thread AND events.seq = turns.last
             WHERE turns.thread = ?1 ORDER BY turns.first",
        )?;
        let rows = query.query_map([thread.to_string()], |row| row.get::<_, String>(0))?;
        let mut turns = vec![];
        for body in rows {
            let event: Event = serde_json::from_str(&body?)?;
            if let EventKind::TurnFinished { usage, .. } = event.kind {
                turns.push((event.at_ms, usage.all));
            }
        }
        Ok(turns)
    }

    pub fn sandboxed_worktrees(&self) -> Result<Vec<PathBuf>> {
        let mut query = self.db.prepare_cached(
            "SELECT local ->> '$.worktree.path' FROM threads
             WHERE iif(json_valid(local), json_type(local, '$.lives_in.sandbox') IS NOT NULL, 0)
             AND json_type(local, '$.worktree.path') = 'text'",
        )?;
        let rows = query.query_map([], |row| row.get::<_, String>(0))?;
        rows.map(|path| Ok(PathBuf::from(path?))).collect()
    }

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

    pub fn pending_outcomes(&self) -> Result<Vec<(ThreadId, SavedOutcome)>> {
        let mut query = self.db.prepare_cached(
            "SELECT inbox.thread, inbox.body FROM threads CROSS JOIN inbox
             ON inbox.thread = threads.id AND inbox.id >= 'permission:' AND inbox.id < 'permission;'
             WHERE inbox.state = 'pending' AND inbox.body IS NOT NULL",
        )?;
        let rows = query.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let read = |row: rusqlite::Result<(String, String)>| {
            let (id, outcome) = row?;
            let id = id.parse().map_err(|_| StoreError::NoThread)?;
            Ok::<_, StoreError>((id, serde_json::from_str(&outcome)?))
        };
        let all = rows.map(read).filter_map(|its| {
            its.inspect_err(|error| {
                tracing::warn!("exception.message" = %error, "kept an outcome that can't be read");
            })
            .ok()
        });
        Ok(all.collect())
    }

    pub fn projects(&self) -> Result<BTreeSet<ProjectId>> {
        let mut query = self
            .db
            .prepare_cached("SELECT DISTINCT project FROM threads")?;
        let rows = query.query_map([], |row| row.get::<_, String>(0))?;
        rows.map(|id| id?.parse().map_err(|_| StoreError::NoThread))
            .collect()
    }

    pub fn worktrees_of(&self, repo: &Path) -> Result<Vec<Worktree>> {
        let mut query = self.db.prepare(
            "SELECT local -> '$.worktree' FROM threads
             WHERE iif(json_valid(local), local ->> '$.repo' = ?1, 0)",
        )?;
        let rows = query.query_map([repo.to_string_lossy()], |row| row.get::<_, String>(0))?;
        let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        let trees = rows.iter().map(|tree| serde_json::from_str(tree));
        Ok(trees.collect::<serde_json::Result<_>>()?)
    }
}

impl Lodgers for BlockingMutex<Reader> {
    fn lives_in(
        &self,
        thread: ThreadId,
    ) -> std::result::Result<Option<(Worktree, LivesIn)>, String> {
        match self.with(|reader| read_local(&reader.db, thread)) {
            Ok(local) => Ok(Some((local.worktree, local.lives_in))),
            Err(StoreError::NoThread) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }
}

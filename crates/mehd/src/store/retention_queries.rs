use super::{Local, Reads, Result, Store, StoreError};
use crate::habitat::{HabitatLocation, Worktree};
use meh_daemon_common::target_columns;
use meh_proto::{
    id::{ProjectId, ThreadId},
    thread::{Summary, ThreadTarget},
};
use rusqlite::{Connection, Params, Row, params};
use serde::de::DeserializeOwned;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

pub const STEP: &str = include_str!("tidying.sql");
pub const FAMILIES: &str = include_str!("retention_queries/families.sql");
pub const EXPIRED: &str = include_str!("retention_queries/expired.sql");

const OPEN: &str = "SELECT id FROM threads WHERE archived_at_ms IS NULL";
const OPEN_WITHOUT_A_FOLDER: &str =
    "SELECT id FROM threads WHERE archived_at_ms IS NULL AND removed IS 1";
const OPEN_THREADS: &str =
    "SELECT id, project, space, chat, summary, kept_ms FROM threads WHERE archived_at_ms IS NULL";
const JUST_BELOW: &str = "SELECT id, archived_at_ms IS NULL FROM threads
     WHERE parent IN (SELECT value FROM json_each(?1)) ORDER BY id";
const WITH_PR: &str = "SELECT id, summary FROM threads WHERE pr_number = ?1
     OR id IN (SELECT thread FROM pull_requests WHERE number = ?1)
     OR id IN (
         SELECT threads.id FROM threads INDEXED BY threads_with_earlier_prs, json_each(earlier_prs)
         WHERE earlier_prs IS NOT NULL AND value ->> '$.number' = ?1
     )";
const ABOUT_TO_FIX: &str = "SELECT DISTINCT thread FROM inbox
     WHERE state = 'waiting' AND starts = 1
     AND iif(json_valid(body), body ->> '$.is' = 'pull_request', 0)";
const BRANCHES: &str = "SELECT id, coalesce(local ->> '$.worktree.branch', '') FROM threads";
const OF_CHATS: &str = "SELECT id, local FROM threads
     WHERE (chat IS NOT NULL OR is_chat IS NOT 0) AND forgotten IS NOT 1";
const WITH_A_FOLDER: &str = "SELECT id, project, space, chat, summary, local
     FROM threads INDEXED BY threads_with_a_folder WHERE removed IS NOT 1 ORDER BY id";
const HAVE_EXPIRED: &str =
    "SELECT id FROM threads INDEXED BY threads_expired WHERE expired_at_ms IS NOT NULL";
const EXPIRED_TO_FORGET: &str = "SELECT id FROM threads
     INDEXED BY threads_expired_to_forget
     WHERE expired_at_ms IS NOT NULL AND removed IS 1 AND forgotten IS NOT 1 ORDER BY id";
const PUT_AWAY: &str = "SELECT id, local, summary ->> '$.pr' IS NOT NULL FROM threads
     WHERE archived_at_ms IS NOT NULL AND removed IS 1 AND forgotten IS NOT 1
     AND archived_at_ms <= ?1";
const OF_THESE: &str = "SELECT id, summary, local FROM threads
     WHERE id IN (SELECT value FROM json_each(?1))";

pub struct OpenThread {
    pub id: ThreadId,
    pub target: ThreadTarget,
    pub summary: Summary,
    pub kept_ms: u64,
}

pub struct PutAway {
    pub thread: ThreadId,
    pub repo: PathBuf,
    pub tree: Worktree,
    pub has_pr: bool,
}

pub struct Below {
    pub id: ThreadId,
    pub is_open: bool,
}

fn all_of<'a>(threads: impl IntoIterator<Item = &'a ThreadId>) -> Result<String> {
    let threads: Vec<_> = threads.into_iter().map(ToString::to_string).collect();
    Ok(serde_json::to_string(&threads)?)
}

pub(super) fn json<T: DeserializeOwned>(row: &Row, at: usize) -> Result<T> {
    Ok(serde_json::from_str(&row.get::<_, String>(at)?)?)
}

pub(super) fn project(row: &Row, at: usize) -> Result<ProjectId> {
    let project: String = row.get(at)?;
    project.parse().map_err(|_| StoreError::NoThread)
}

pub(super) fn target(row: &Row, at: usize) -> Result<ThreadTarget> {
    target_columns::read(row, at)?.ok_or(StoreError::NoThread)
}

pub(super) fn id(row: &Row) -> Result<ThreadId> {
    let id: String = row.get(0)?;
    id.parse().map_err(|_| StoreError::NoThread)
}

pub fn has_expired(db: &Connection, thread: ThreadId) -> Result<bool> {
    let expired = "SELECT EXISTS (SELECT 1 FROM threads WHERE id = ?1
         AND iif(json_valid(summary), summary ->> '$.expired_at_ms', NULL) IS NOT NULL)";
    let mut query = db.prepare_cached(expired)?;
    Ok(query.query_row([thread.to_string()], |row| row.get(0))?)
}

impl Reads<'_> {
    pub(super) fn each<T>(
        &self,
        query: &str,
        its: impl Params,
        read: impl Fn(&Row) -> Result<T>,
    ) -> Result<Vec<T>> {
        let mut query = self.db.prepare_cached(query)?;
        let mut rows = query.query(its)?;
        let mut all = vec![];
        while let Some(row) = rows.next()? {
            all.push(read(row)?);
        }
        Ok(all)
    }

    pub fn open(&self) -> Result<BTreeSet<ThreadId>> {
        Ok(self.each(OPEN, [], id)?.into_iter().collect())
    }

    pub fn open_without_a_folder(&self) -> Result<BTreeSet<ThreadId>> {
        Ok(self
            .each(OPEN_WITHOUT_A_FOLDER, [], id)?
            .into_iter()
            .collect())
    }

    pub fn open_threads(&self) -> Result<Vec<OpenThread>> {
        self.each(OPEN_THREADS, [], |row| {
            Ok(OpenThread {
                id: id(row)?,
                target: target(row, 1)?,
                summary: json(row, 4)?,
                kept_ms: row.get::<_, i64>(5)?.cast_unsigned(),
            })
        })
    }

    pub fn just_below(&self, threads: &[ThreadId]) -> Result<Vec<Below>> {
        self.each(JUST_BELOW, [all_of(threads)?], |row| {
            Ok(Below {
                id: id(row)?,
                is_open: row.get(1)?,
            })
        })
    }

    pub fn branches(&self) -> Result<BTreeMap<ThreadId, String>> {
        let all = self.each(BRANCHES, [], |row| Ok((id(row)?, row.get(1)?)))?;
        Ok(all.into_iter().collect())
    }

    pub fn with_pr(&self, number: u64) -> Result<Vec<(ThreadId, Summary)>> {
        self.each(WITH_PR, [number.cast_signed()], |row| {
            Ok((id(row)?, json(row, 1)?))
        })
    }

    pub fn about_to_fix(&self) -> Result<Vec<ThreadId>> {
        self.each(ABOUT_TO_FIX, [], id)
    }

    pub fn repos_of_chats(&self) -> Result<Vec<PathBuf>> {
        let all = self.each(OF_CHATS, [], |row| json::<Local>(row, 1))?;
        let chats = all.into_iter().filter(|local| local.is_chat);
        Ok(chats.map(|local| local.repo).collect())
    }

    pub fn with_a_folder(&self) -> Result<Vec<(ThreadId, ThreadTarget, Summary, Local)>> {
        self.each(WITH_A_FOLDER, [], |row| {
            Ok((id(row)?, target(row, 1)?, json(row, 4)?, json(row, 5)?))
        })
    }

    pub fn expired(&self) -> Result<Vec<ThreadId>> {
        self.each(HAVE_EXPIRED, [], id)
    }

    pub fn to_forget(&self) -> Result<Vec<ThreadId>> {
        self.each(EXPIRED_TO_FORGET, [], id)
    }

    pub fn put_away_by(&self, archived_by_ms: u64) -> Result<Vec<PutAway>> {
        let by = i64::try_from(archived_by_ms).unwrap_or(i64::MAX);
        let all = self.each(PUT_AWAY, [by], |row| {
            Ok((id(row)?, json::<Local>(row, 1)?, row.get(2)?))
        })?;
        let all = all.into_iter().filter(|(_, local, _)| !local.is_chat);
        let all = all.map(|(thread, local, has_pr)| PutAway {
            thread,
            repo: local.repo,
            tree: local.worktree,
            has_pr,
        });
        Ok(all.collect())
    }

    pub fn these(&self, threads: &BTreeSet<ThreadId>) -> Result<Vec<(ThreadId, Summary, Local)>> {
        self.each(OF_THESE, [all_of(threads)?], |row| {
            Ok((id(row)?, json(row, 1)?, json(row, 2)?))
        })
    }

    pub fn worktrees(&self) -> Result<Vec<(ThreadId, Worktree, HabitatLocation)>> {
        self.each("SELECT id, local FROM threads", [], |row| {
            let local = json::<Local>(row, 1)?;
            Ok((id(row)?, local.worktree, local.lives_in))
        })
    }
}

impl Store {
    pub fn keep(&self, thread: ThreadId, at_ms: u64) -> Result<()> {
        self.db.execute(
            "UPDATE threads SET kept_ms = ?2 WHERE id = ?1",
            params![thread.to_string(), at_ms.cast_signed()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;

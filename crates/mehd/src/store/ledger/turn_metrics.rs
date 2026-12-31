use super::super::{Failure, Reads, Result};
use crate::habitat::{CommitStatsCursor, CommitStatsResult};
use meh_link::api::usage::{Did, TurnUsed};
use meh_proto::id::ThreadId;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

pub const COUNTED: &str = "CREATE TABLE commits_counted (
         thread TEXT PRIMARY KEY REFERENCES threads (id) ON DELETE CASCADE,
         upto TEXT,
         since_ms INTEGER NOT NULL
     ) STRICT, WITHOUT ROWID;
     INSERT INTO commits_counted (thread, since_ms)
         SELECT id, CAST(unixepoch('subsec') * 1000 AS INTEGER) FROM threads;";

const MOST_LOOKED_THROUGH: i64 = 2000;
const MADE_UP_FOR_WITHIN_MS: u64 = 24 * 60 * 60 * 1000;

const TURN: &str = "SELECT first FROM (
         SELECT first, last FROM turns WHERE thread = ?1 AND first <= ?2
         ORDER BY first DESC LIMIT 1)
     WHERE last = ?2";

macro_rules! readable {
    () => {
        "(SELECT seq, iif(json_valid(body), body, '{}') AS body FROM events
             WHERE thread = ?1 AND seq BETWEEN ?2 AND ?3)"
    };
}

const STEPS: &str = concat!(
    "SELECT count(*), coalesce(sum(status = 'failed'), 0) FROM (
         SELECT body ->> '$.status' AS status, max(seq) FROM ",
    readable!(),
    " WHERE body ->> '$.kind' = 'step' GROUP BY body ->> '$.id')"
);

const SAID: &str = concat!(
    "SELECT coalesce(sum(kind = 'compacted'), 0), coalesce(sum(kind = 'asked'), 0),
         coalesce(sum(kind = 'user_message' AND device IS NOT NULL AND NOT queued), 0),
         coalesce(max(kind = 'blocked'), 0)
     FROM (SELECT body ->> '$.kind' AS kind, body ->> '$.device' AS device,
             coalesce(body ->> '$.queued', 0) AS queued FROM ",
    readable!(),
    ")"
);

const DELIVERED: &str = concat!(
    "SELECT each.value FROM ",
    readable!(),
    " AS its, json_each(its.body, '$.messages') AS each
     WHERE its.body ->> '$.kind' = 'delivered' AND each.type = 'text'"
);

const WAS_YOURS: &str = "SELECT body ->> '$.device' IS NOT NULL FROM events
     WHERE thread = ?1 AND seq <= ?2 AND iif(json_valid(body),
         body ->> '$.kind' = 'user_message' AND body ->> '$.id' = ?3, 0)
     ORDER BY seq DESC LIMIT 1";

pub fn count(
    db: &Connection,
    thread: &str,
    last: i64,
    says_when_blocked: bool,
) -> Result<Option<Did>> {
    let first: Option<i64> = db
        .prepare_cached(TURN)?
        .query_row(params![thread, last], |row| row.get(0))
        .optional()?;
    let Some(first) = first else {
        return Ok(None);
    };
    let its = params![thread, first, last];
    let number = |row: &rusqlite::Row, at| {
        let number: rusqlite::Result<i64> = row.get(at);
        number.map(i64::cast_unsigned)
    };
    let (steps, failed) = db
        .prepare_cached(STEPS)?
        .query_row(its, |row| Ok((number(row, 0)?, number(row, 1)?)))?;
    let mut said = db.prepare_cached(SAID)?;
    let (compacted, asked, said_at_once, was_blocked) = said.query_row(its, |row| {
        let was_blocked: bool = row.get(3)?;
        let (compacted, asked) = (number(row, 0)?, number(row, 1)?);
        Ok((compacted, asked, number(row, 2)?, was_blocked))
    })?;
    let mut delivered = db.prepare_cached(DELIVERED)?;
    let delivered = delivered.query_map(its, |row| row.get::<_, String>(0))?;
    let mut was_yours = db.prepare_cached(WAS_YOURS)?;
    let mut messages = said_at_once;
    for id in delivered {
        let is_yours: Option<bool> = was_yours
            .query_row(params![thread, last, id?], |row| row.get(0))
            .optional()?;
        messages += u64::from(is_yours == Some(true));
    }
    Ok(Some(Did {
        messages,
        steps,
        failed,
        compacted,
        asked,
        was_blocked: says_when_blocked.then_some(was_blocked),
    }))
}

pub fn count_what_each_did(tx: &Transaction) -> std::result::Result<(), Failure> {
    let mut query = tx.prepare(
        "SELECT number, turn ->> '$.thread', turn ->> '$.seq' FROM used
         WHERE iif(json_valid(turn),
             typeof(turn ->> '$.thread') = 'text' AND typeof(turn ->> '$.seq') = 'integer', 0)",
    )?;
    let turns = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    let turns: Vec<(i64, String, i64)> = turns.collect::<rusqlite::Result<_>>()?;
    let mut teach =
        tx.prepare("UPDATE used SET turn = json_set(turn, '$.did', json(?2)) WHERE number = ?1")?;
    for (number, thread, seq) in turns {
        if let Some(did) = count(tx, &thread, seq, false)? {
            teach.execute(params![number, serde_json::to_string(&did)?])?;
        }
    }
    Ok(())
}

impl Reads<'_> {
    pub fn commits_counted(&self, thread: ThreadId) -> Result<CommitStatsCursor> {
        let mut query = self
            .db
            .prepare_cached("SELECT upto, since_ms FROM commits_counted WHERE thread = ?1")?;
        let counted = query.query_row([thread.to_string()], |row| {
            Ok(CommitStatsCursor {
                reflog_cursor: row.get(0)?,
                since_ms: row.get::<_, i64>(1)?.cast_unsigned(),
            })
        });
        Ok(counted.optional()?.unwrap_or_default())
    }

    pub fn commits_uncounted(&self, only: Option<ThreadId>, now_ms: u64) -> Result<Vec<TurnUsed>> {
        let mut query = self.db.prepare_cached(
            "WITH newest AS (
                 SELECT number, turn, turn ->> '$.thread' AS thread FROM (
                     SELECT number, iif(json_valid(turn), turn, '{}') AS turn FROM used
                     ORDER BY number DESC LIMIT ?1))
             SELECT number, turn FROM newest LEFT JOIN commits_counted AS counted
                 ON counted.thread = newest.thread
             WHERE turn ->> '$.made' IS NULL AND (?2 IS NULL OR newest.thread = ?2)
                 AND turn ->> '$.ended_ms' > max(?3, coalesce(counted.since_ms, 0))
             ORDER BY number",
        )?;
        let only = only.map(|thread| thread.to_string());
        let since = now_ms.saturating_sub(MADE_UP_FOR_WITHIN_MS).cast_signed();
        let turns = query.query_map(params![MOST_LOOKED_THROUGH, only, since], |row| {
            Ok((row.get::<_, i64>(0)? as u64, row.get::<_, String>(1)?))
        })?;
        let mut found = vec![];
        for turn in turns {
            let (number, body) = turn?;
            match super::read_turn(number, &body) {
                Ok(turn) => found.push(turn),
                Err(error) => {
                    tracing::warn!("exception.message" = %error, number, "left out a turn that can't be read");
                }
            }
        }
        Ok(found)
    }
}

pub fn made(
    tx: &Transaction,
    thread: ThreadId,
    seq: u64,
    its: &CommitStatsResult,
    until_ms: u64,
) -> Result<bool> {
    let id = thread.to_string();
    let written: Option<(i64, String)> = tx
        .query_row(
            "SELECT number, turn FROM used WHERE iif(json_valid(turn),
                 turn ->> '$.thread' = ?1 AND turn ->> '$.seq' = ?2
                     AND turn ->> '$.made' IS NULL, 0)
             ORDER BY number DESC LIMIT 1",
            params![id, seq.cast_signed()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((number, turn)) = written else {
        return Ok(false);
    };
    if its.stats.is_some() {
        let turn = TurnUsed {
            made: its.stats,
            ..serde_json::from_str(&turn)?
        };
        tx.execute("DELETE FROM used WHERE number = ?1", [number])?;
        super::write(tx, &turn)?;
    }
    tx.execute(
        "INSERT OR REPLACE INTO commits_counted (thread, upto, since_ms)
             SELECT id, ?2, ?3 FROM threads WHERE id = ?1",
        params![id, its.reflog_cursor, until_ms.cast_signed()],
    )?;
    Ok(its.stats.is_some())
}

#[cfg(test)]
mod tests;

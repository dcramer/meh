use super::{Result, Store};
use meh_proto::{
    event::{Awaited, Event, EventKind},
    id::ThreadId,
    pr::PrDetail,
    thread::Summary,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::de::DeserializeOwned;

pub const STEP: &str = include_str!("pull_requests.sql");

#[derive(Clone, Debug, PartialEq)]
pub struct ItsPullRequest {
    pub known: PrDetail,
    pub before_review: Option<PrDetail>,
    pub failure_told: Option<String>,
}

fn read<T: DeserializeOwned>(thread: ThreadId, body: &str) -> Option<T> {
    match serde_json::from_str(body) {
        Ok(read) => Some(read),
        Err(error) => {
            meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't read a thread's pull request");
            None
        }
    }
}

fn of(db: &Connection, thread: ThreadId) -> Result<Option<ItsPullRequest>> {
    let mut query = db.prepare_cached(
        "SELECT known, before_review, failure_told FROM pull_requests WHERE thread = ?1",
    )?;
    let row = query.query_row([thread.to_string()], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get(2)?,
        ))
    });
    let Some((known, before, failure_told)) = row.optional()? else {
        return Ok(None);
    };
    let Some(known) = read(thread, &known) else {
        let forget = "DELETE FROM pull_requests WHERE thread = ?1";
        db.execute(forget, [thread.to_string()])?;
        return Ok(None);
    };
    let before_review = before.as_deref().map(|before| read(thread, before));
    if before_review == Some(None) {
        begin_waiting(db, thread, &known)?;
    }
    Ok(Some(ItsPullRequest {
        before_review: before_review.map(|before| before.unwrap_or_else(|| known.clone())),
        known,
        failure_told,
    }))
}

fn begin_waiting(db: &Connection, thread: ThreadId, since: &PrDetail) -> Result<()> {
    db.execute(
        "UPDATE pull_requests SET before_review = ?2 WHERE thread = ?1",
        [thread.to_string(), serde_json::to_string(since)?],
    )?;
    Ok(())
}

pub fn know(db: &Connection, thread: ThreadId, pr: &PrDetail, still_fails: bool) -> Result<()> {
    db.execute(
        "INSERT INTO pull_requests (thread, known) VALUES (?1, ?2)
         ON CONFLICT (thread) DO UPDATE SET
             known = excluded.known, failure_told = iif(?3, failure_told, NULL)",
        params![thread.to_string(), serde_json::to_string(pr)?, still_fails],
    )?;
    Ok(())
}

pub fn failure_is_told(db: &Connection, thread: ThreadId, commit: &str) -> Result<()> {
    db.execute(
        "UPDATE pull_requests SET failure_told = ?2 WHERE thread = ?1",
        [&thread.to_string(), commit],
    )?;
    Ok(())
}

pub fn follow(db: &Connection, thread: ThreadId, event: &Event, summary: &Summary) -> Result<()> {
    let is_for_a_review = |what: &Awaited| *what == Awaited::Review;
    let waits = summary.waits.iter();
    let waits = waits.filter(|wait| is_for_a_review(&wait.what)).count();
    match &event.kind {
        EventKind::Waiting(wait) if is_for_a_review(&wait.what) => {
            let Some(its) = of(db, thread)? else {
                return Ok(());
            };
            let is_the_same = |before: &PrDetail| waits > 1 && before.is_the_same_as(&its.known);
            if !its.before_review.as_ref().is_some_and(is_the_same) {
                begin_waiting(db, thread, &its.known)?;
            }
        }
        EventKind::WaitOver { .. } if waits == 0 => {
            db.execute(
                "UPDATE pull_requests SET before_review = NULL
                 WHERE thread = ?1 AND before_review IS NOT NULL",
                [thread.to_string()],
            )?;
        }
        _ => {}
    }
    Ok(())
}

impl Store {
    pub fn pull_request(&self, thread: ThreadId) -> Result<Option<ItsPullRequest>> {
        of(&self.db, thread)
    }
}

#[cfg(test)]
mod tests;

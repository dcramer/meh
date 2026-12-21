use super::{Result, Store};
use meh_proto::id::ThreadId;
use meh_thread::ItsPullRequest;
use rusqlite::{Connection, OptionalExtension, params};

pub const STEP: &str = include_str!("pull_requests.sql");
pub const EARLIER: &str = include_str!("pull_requests/earlier.sql");

pub fn know(db: &Connection, thread: ThreadId, its: &ItsPullRequest) -> Result<()> {
    let known = serde_json::to_string(&its.known)?;
    db.execute(
        "INSERT INTO pull_requests (thread, known, failure_told) VALUES (?1, ?2, ?3)
         ON CONFLICT (thread) DO UPDATE SET
             known = excluded.known, failure_told = excluded.failure_told",
        params![thread.to_string(), known, its.failure_told],
    )?;
    Ok(())
}

impl Store {
    pub fn pull_request(&self, thread: ThreadId) -> Result<Option<ItsPullRequest>> {
        let mut query = self
            .db
            .prepare_cached("SELECT known, failure_told FROM pull_requests WHERE thread = ?1")?;
        let row = query.query_row([thread.to_string()], |row| {
            Ok((row.get::<_, String>(0)?, row.get(1)?))
        });
        let Some((known, failure_told)) = row.optional()? else {
            return Ok(None);
        };
        match serde_json::from_str(&known) {
            Ok(known) => Ok(Some(ItsPullRequest {
                known,
                failure_told,
            })),
            Err(error) => {
                meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't read a thread's pull request");
                let forget = "DELETE FROM pull_requests WHERE thread = ?1";
                self.db.execute(forget, [thread.to_string()])?;
                Ok(None)
            }
        }
    }
}

#[cfg(test)]
mod tests;

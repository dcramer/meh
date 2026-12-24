use super::{Result, Store};
use meh_proto::id::ThreadId;
use meh_thread::ItsPullRequest;
use rusqlite::{Connection, params};

pub const STEP: &str = include_str!("pull_requests.sql");
pub const EARLIER: &str = include_str!("pull_requests/earlier.sql");
pub const SEVERAL: &str = include_str!("pull_requests/several.sql");

const FORGET: &str = "DELETE FROM pull_requests WHERE thread = ?1 AND url = ?2";

pub fn know(db: &Connection, thread: ThreadId, its: &ItsPullRequest) -> Result<()> {
    let (thread, pr) = (thread.to_string(), &its.known);
    db.execute(
        "DELETE FROM pull_requests
         WHERE thread = ?1 AND url <> ?2 AND ?3 <> ''
         AND iif(json_valid(known), known ->> '$.node' = ?3, 0)",
        params![thread, pr.url, pr.node],
    )?;
    let known = serde_json::to_string(pr)?;
    db.execute(
        "INSERT INTO pull_requests (thread, url, number, known, failure_told)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (thread, url) DO UPDATE SET
             known = excluded.known, failure_told = excluded.failure_told",
        params![
            thread,
            pr.url,
            pr.number.cast_signed(),
            known,
            its.failure_told
        ],
    )?;
    Ok(())
}

impl Store {
    pub fn pull_requests(&self, thread: ThreadId) -> Result<Vec<ItsPullRequest>> {
        let mut query = self.db.prepare_cached(
            "SELECT url, known, failure_told FROM pull_requests WHERE thread = ?1 ORDER BY number",
        )?;
        let rows = query.query_map([thread.to_string()], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
        let rows: Vec<(String, String, Option<String>)> = rows.collect::<rusqlite::Result<_>>()?;
        let mut all = vec![];
        for (url, known, failure_told) in rows {
            match serde_json::from_str(&known) {
                Ok(known) => all.push(ItsPullRequest {
                    known,
                    failure_told,
                }),
                Err(error) => {
                    meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't read a thread's pull request");
                    self.db.execute(FORGET, [thread.to_string(), url])?;
                }
            }
        }
        Ok(all)
    }
}

#[cfg(test)]
mod tests;

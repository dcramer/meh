use super::{Result, Store};
use meh_proto::{id::ThreadId, remote::are_at_one_site};
use meh_thread::{FailureTracker, ItsPullRequest, PrFailure};
use rusqlite::{Connection, params};

pub const STEP: &str = include_str!("pull_requests.sql");
pub const EARLIER: &str = include_str!("pull_requests/earlier.sql");
pub const SEVERAL: &str = include_str!("pull_requests/several.sql");
pub const FIXING: &str = include_str!("pull_requests/fixing.sql");

const FORGET: &str = "DELETE FROM pull_requests WHERE thread = ?1 AND url = ?2";

pub fn know(db: &Connection, thread: ThreadId, its: &ItsPullRequest) -> Result<()> {
    let (thread, pr) = (thread.to_string(), &its.known);
    let mut with_its_name = db.prepare_cached(
        "SELECT url FROM pull_requests
         WHERE thread = ?1 AND url <> ?2 AND ?3 <> ''
         AND iif(json_valid(known), known ->> '$.node' = ?3, 0)",
    )?;
    let urls = with_its_name.query_map(params![thread, pr.url, pr.node], |row| row.get(0))?;
    let urls = urls.collect::<rusqlite::Result<Vec<String>>>()?;
    for url in urls.iter().filter(|url| are_at_one_site(url, &pr.url)) {
        db.execute(FORGET, params![thread, url])?;
    }
    let (known, fixing) = (
        serde_json::to_string(pr)?,
        serde_json::to_string(&its.fixing)?,
    );
    db.execute(
        "INSERT INTO pull_requests (thread, url, number, known, failure_told, fixing)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (thread, url) DO UPDATE SET
             known = excluded.known, failure_told = excluded.failure_told,
             fixing = excluded.fixing",
        params![
            thread,
            pr.url,
            pr.number.cast_signed(),
            known,
            its.failure_told,
            fixing
        ],
    )?;
    Ok(())
}

struct Row {
    url: String,
    known: String,
    failure_told: Option<String>,
    fixing: Option<String>,
}

impl Row {
    fn read(self) -> Result<ItsPullRequest> {
        let known = serde_json::from_str(&self.known)?;
        let fixing = self.fixing.and_then(|its| serde_json::from_str(&its).ok());
        let fixing = fixing.unwrap_or_else(|| FailureTracker::told(PrFailure::of(&known)));
        Ok(ItsPullRequest {
            known,
            failure_told: self.failure_told,
            fixing,
        })
    }
}

impl Store {
    pub fn pull_requests(&self, thread: ThreadId) -> Result<Vec<ItsPullRequest>> {
        let mut query = self.db.prepare_cached(
            "SELECT url, known, failure_told, fixing FROM pull_requests
             WHERE thread = ?1 ORDER BY number",
        )?;
        let rows = query.query_map([thread.to_string()], |row| {
            Ok(Row {
                url: row.get(0)?,
                known: row.get(1)?,
                failure_told: row.get(2)?,
                fixing: row.get(3)?,
            })
        })?;
        let mut all = vec![];
        for row in rows.collect::<rusqlite::Result<Vec<_>>>()? {
            let url = row.url.clone();
            match row.read() {
                Ok(its) => all.push(its),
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

use super::{APART, Reads, Result, Store, StoreError, exists};
use meh_proto::{event::Event, id::ThreadId};
use rusqlite::params;

pub struct Logged {
    pub seq: u64,
    body: String,
    is_apart: bool,
}

impl Reads<'_> {
    pub fn logged_before(
        &self,
        thread: ThreadId,
        after: u64,
        before: Option<u64>,
        limit: usize,
    ) -> Result<Vec<Logged>> {
        let _at_one_moment = self.db.unchecked_transaction()?;
        if !exists(self.db, thread)? {
            return Err(StoreError::NoThread);
        }
        let before = before.map_or(i64::MAX, u64::cast_signed);
        self.each(
            "SELECT seq, body, iif(json_valid(body), body ->> ('$.' || ?5) IS NOT NULL, 0)
             FROM events WHERE thread = ?1 AND seq > ?2 AND seq < ?3
             ORDER BY seq DESC LIMIT ?4",
            params![
                thread.to_string(),
                after.cast_signed(),
                before,
                limit as i64,
                APART
            ],
            |row| {
                Ok(Logged {
                    seq: row.get::<_, i64>(0)?.cast_unsigned(),
                    body: row.get(1)?,
                    is_apart: row.get(2)?,
                })
            },
        )
    }
}

impl Store {
    pub fn read_whole(&self, thread: ThreadId, logged: &Logged) -> Option<Event> {
        self.reconstruct_event(thread, &logged.body, logged.is_apart)
            .inspect_err(|error| {
                tracing::warn!("exception.message" = %error, seq = logged.seq, "couldn't search what can't be read");
            })
            .ok()
    }
}

impl Logged {
    pub fn read(&self) -> Option<Event> {
        (!self.is_apart)
            .then(|| serde_json::from_str(&self.body).ok())
            .flatten()
    }
}

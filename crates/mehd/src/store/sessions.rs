use super::{Local, Reads, Result, StoreError};
use meh_proto::id::ThreadId;
use rusqlite::{Connection, params};

pub const STEP: &str = "CREATE TABLE sessions (
         thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
         id TEXT NOT NULL,
         PRIMARY KEY (thread, id)
     ) STRICT, WITHOUT ROWID;
     INSERT INTO sessions (thread, id)
     SELECT id, local ->> '$.session' FROM threads
     WHERE iif(json_valid(local), json_type(local, '$.session') = 'text', 0);";

pub fn note(db: &Connection, thread: ThreadId, local: &Local) -> Result<()> {
    if let Some(session) = &local.session {
        db.prepare_cached("INSERT OR IGNORE INTO sessions (thread, id) VALUES (?1, ?2)")?
            .execute(params![thread.to_string(), session])?;
    }
    Ok(())
}

impl Reads<'_> {
    pub fn sessions(&self) -> Result<Vec<(String, ThreadId)>> {
        let mut query = self.db.prepare("SELECT id, thread FROM sessions")?;
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get::<_, String>(1)?)))?;
        rows.map(|row| {
            let (session, thread) = row?;
            Ok((session, thread.parse().map_err(|_| StoreError::NoThread)?))
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Change, STEPS, Store, tests::with_thread};
    use super::*;
    use crate::migrate::migrate;

    fn known(store: &Store) -> Vec<String> {
        let all = store.reads().sessions().unwrap();
        all.into_iter().map(|(session, _)| session).collect()
    }

    #[test]
    fn a_thread_keeps_the_name_of_each_session_until_its_deleted() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        assert_eq!(known(&store), [""; 0]);
        for session in [Some("one"), Some("one"), None, Some("two"), None] {
            let local = Local {
                session: session.map(str::to_owned),
                ..store.local(thread).unwrap()
            };
            let change = Change {
                local: Some(local),
                ..Change::default()
            };
            store.commit(thread, 5, &change).unwrap();
        }
        assert_eq!(known(&store), ["one", "two"]);
        store.delete(thread, 6).unwrap();
        assert_eq!(known(&store), [""; 0]);
    }

    #[test]
    fn sessions_from_before_are_known_and_damaged_threads_dont_matter() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..47]).unwrap();
        let add = "INSERT INTO threads (id, project, summary, local) VALUES (?1, 'p', '{}', ?2)";
        for (id, local) in [
            ("a", r#"{"session": "one"}"#),
            ("b", r#"{"session": null}"#),
            ("c", "{}"),
            ("d", "not json"),
        ] {
            db.execute(add, [id, local]).unwrap();
        }
        migrate(&mut db, None, &STEPS).unwrap();
        let all = "SELECT group_concat(thread || ' ' || id) FROM sessions";
        let all: String = db.query_row(all, [], |row| row.get(0)).unwrap();
        assert_eq!(all, "a one");
    }
}

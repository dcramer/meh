use super::{Local, Reads, Result, Store, StoreError};
use crate::habitat::LivesIn;
use meh_proto::id::{ProfileId, ThreadId};
use rusqlite::{Connection, params};

pub const STEP: &str = "CREATE TABLE sessions (
         thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
         id TEXT NOT NULL,
         PRIMARY KEY (thread, id)
     ) STRICT, WITHOUT ROWID;
     INSERT INTO sessions (thread, id)
     SELECT id, local ->> '$.session' FROM threads
     WHERE iif(json_valid(local), json_type(local, '$.session') = 'text', 0);";

pub const OUTLIVE_THEIR_THREAD: &str = "
     ALTER TABLE sessions RENAME TO sessions_before;
     CREATE TABLE sessions (
         thread TEXT NOT NULL,
         id TEXT NOT NULL,
         profile TEXT NOT NULL,
         PRIMARY KEY (thread, id)
     ) STRICT, WITHOUT ROWID;
     CREATE INDEX sessions_by_id ON sessions (id);
     INSERT INTO sessions (thread, id, profile)
     SELECT its.thread, its.id, of.summary ->> '$.profile'
     FROM sessions_before its JOIN threads of ON of.id = its.thread
     WHERE iif(json_valid(of.summary), json_type(of.summary, '$.profile') = 'text', 0)
     AND iif(json_valid(of.local), json_type(of.local, '$.lives_in.sandbox') IS NULL, 0);
     DROP TABLE sessions_before;";

const LEFT: &str = "SELECT its.profile, its.thread, its.id FROM sessions its
     WHERE NOT EXISTS (
         SELECT 1 FROM sessions other JOIN threads ON threads.id = other.thread
         WHERE other.id = its.id
         AND other.thread NOT IN (SELECT id FROM threads WHERE expired_at_ms IS NOT NULL)
     ) ORDER BY its.thread, its.id";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Left {
    pub thread: ThreadId,
    pub session: String,
}

pub fn note(db: &Connection, thread: ThreadId, local: &Local) -> Result<()> {
    let is_kept_in_a_sandbox = matches!(local.lives_in, LivesIn::Sandbox(_));
    if let Some(session) = local.session.as_ref().filter(|_| !is_kept_in_a_sandbox) {
        db.prepare_cached(
            "INSERT OR IGNORE INTO sessions (thread, id, profile)
             SELECT id, ?2, summary ->> '$.profile' FROM threads WHERE id = ?1",
        )?
        .execute(params![thread.to_string(), session])?;
    }
    Ok(())
}

impl Reads<'_> {
    pub fn sessions(&self) -> Result<Vec<(String, ThreadId)>> {
        let theirs = "SELECT its.id, its.thread FROM sessions its
             JOIN threads ON threads.id = its.thread";
        let mut query = self.db.prepare(theirs)?;
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get::<_, String>(1)?)))?;
        rows.map(|row| {
            let (session, thread) = row?;
            Ok((session, thread.parse().map_err(|_| StoreError::NoThread)?))
        })
        .collect()
    }

    pub fn sessions_left(&self) -> Result<Vec<(ProfileId, Left)>> {
        let mut query = self.db.prepare_cached(LEFT)?;
        let rows = query.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get(2)?,
            ))
        })?;
        let mut left = vec![];
        for row in rows {
            let (profile, thread, session) = row?;
            if let (Ok(profile), Ok(thread)) = (profile.parse(), thread.parse()) {
                left.push((profile, Left { thread, session }));
            }
        }
        Ok(left)
    }
}

impl Store {
    pub fn has_forgotten(&self, left: &Left) -> Result<()> {
        self.db.execute(
            "DELETE FROM sessions WHERE thread = ?1 AND id = ?2",
            params![left.thread.to_string(), left.session],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Change, STEPS, tests::with_thread};
    use super::*;
    use crate::habitat::{SandboxInstance, sandbox::layout::SandboxLayout};
    use meh_daemon_common::migrate::migrate;

    fn known(store: &Store) -> Vec<String> {
        let all = store.reads().sessions().unwrap();
        all.into_iter().map(|(session, _)| session).collect()
    }

    fn left(store: &Store) -> Vec<Left> {
        let all = store.reads().sessions_left().unwrap();
        all.into_iter().map(|(_, left)| left).collect()
    }

    fn is_in(store: &mut Store, thread: ThreadId, session: &str, lives_in: LivesIn) {
        let local = Local {
            session: Some(session.to_owned()),
            lives_in,
            ..store.local(thread).unwrap()
        };
        let change = Change {
            local: Some(local),
            ..Change::default()
        };
        store.commit(thread, 5, &change).unwrap();
    }

    #[test]
    fn a_threads_sessions_are_left_once_its_deleted() {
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
        assert_eq!(left(&store), []);
        store.delete(thread, 6).unwrap();
        assert_eq!(known(&store), [""; 0]);
        let both = left(&store);
        let sessions = both.iter().map(|its| &*its.session);
        assert_eq!(sessions.collect::<Vec<_>>(), ["one", "two"]);
        store.has_forgotten(&both[0]).unwrap();
        assert_eq!(left(&store), both[1..]);
    }

    #[test]
    fn a_session_that_another_thread_has_too_stays_until_both_are_gone() {
        let mut store = Store::in_memory().unwrap();
        let both = [with_thread(&mut store).0, with_thread(&mut store).0];
        for thread in both {
            is_in(&mut store, thread, "one", LivesIn::Host);
        }
        store.delete(both[0], 6).unwrap();
        assert_eq!(left(&store), []);
        store.delete(both[1], 7).unwrap();
        assert_eq!(left(&store).len(), 2);
    }

    #[test]
    fn an_expired_threads_sessions_are_left_too_unless_another_thread_has_them() {
        let mut store = Store::in_memory().unwrap();
        let (expired, open) = (with_thread(&mut store).0, with_thread(&mut store).0);
        for (thread, session) in [(expired, "own"), (expired, "shared"), (open, "shared")] {
            is_in(&mut store, thread, session, LivesIn::Host);
        }
        assert_eq!(left(&store), []);
        store
            .append(expired, 7, meh_proto::event::EventKind::Expired)
            .unwrap();
        let left = left(&store);
        let its: Vec<_> = left.iter().map(|its| (its.thread, &*its.session)).collect();
        assert_eq!(its, [(expired, "own")]);
    }

    #[test]
    fn a_sandboxes_sessions_go_with_the_sandbox() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let instance = SandboxInstance {
            room: SandboxLayout::for_thread("/rooms".as_ref(), thread),
            store: "/stores/acme/api.git".into(),
            repository: "acme/api".to_owned(),
        };
        is_in(&mut store, thread, "one", LivesIn::Sandbox(instance));
        store.delete(thread, 6).unwrap();
        assert_eq!(left(&store), []);
    }

    #[test]
    fn sessions_from_before_are_known_and_damaged_threads_dont_matter() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..47]).unwrap();
        let add = "INSERT INTO threads (id, project, summary, local) VALUES (?1, 'p', ?2, ?3)";
        let paid = r#"{"profile": "mine"}"#;
        for (id, summary, local) in [
            ("a", paid, r#"{"session": "one", "lives_in": "host"}"#),
            ("b", paid, r#"{"session": null}"#),
            ("c", paid, "{}"),
            ("d", paid, "not json"),
            ("e", "not json", r#"{"session": "two"}"#),
            (
                "f",
                paid,
                r#"{"session": "three", "lives_in": {"sandbox": {}}}"#,
            ),
            ("g", paid, r#"{"session": "four"}"#),
        ] {
            db.execute(add, [id, summary, local]).unwrap();
        }
        migrate(&mut db, None, &STEPS).unwrap();
        let all = "SELECT group_concat(thread || ' ' || id || ' ' || profile) FROM sessions";
        let all: String = db.query_row(all, [], |row| row.get(0)).unwrap();
        assert_eq!(all, "a one mine,g four mine");
    }
}

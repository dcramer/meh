use super::{Result, Store};
use meh_proto::id::ThreadId;
use std::collections::BTreeMap;

pub const STEP: &str = "CREATE TABLE server_names (
         thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
         name TEXT NOT NULL,
         server TEXT NOT NULL,
         PRIMARY KEY (thread, name),
         UNIQUE (thread, server)
     ) STRICT, WITHOUT ROWID;";

pub type ServerNames = BTreeMap<String, String>;

impl Store {
    pub fn server_names(&self, thread: ThreadId) -> Result<ServerNames> {
        let mut names = self
            .db
            .prepare_cached("SELECT name, server FROM server_names WHERE thread = ?1")?;
        let names = names.query_map([thread.to_string()], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(names.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_server_names(
        &mut self,
        thread: ThreadId,
        names: &ServerNames,
    ) -> Result<ServerNames> {
        let tx = self.db.transaction()?;
        for (name, server) in names {
            tx.execute(
                "INSERT OR IGNORE INTO server_names (thread, name, server) VALUES (?1, ?2, ?3)",
                [&thread.to_string(), name, server],
            )?;
        }
        tx.commit()?;
        self.server_names(thread)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::{STEPS, tests::with_thread},
        *,
    };
    use meh_daemon_common::migrate::migrate;
    use rusqlite::Connection;

    #[test]
    fn a_thread_from_before_gets_names_and_each_stays_with_its_server() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..59]).unwrap();
        let mut store = Store::of(db, None);
        let (thread, _) = with_thread(&mut store);
        let mut store = Store::prepare(store.db, None).unwrap();
        assert!(store.server_names(thread).unwrap().is_empty());
        let named =
            |name: &str, server: &str| ServerNames::from([(name.to_owned(), server.to_owned())]);
        store
            .add_server_names(thread, &named("tracker", "1"))
            .unwrap();
        for other in [named("tracker", "2"), named("tracker2", "1")] {
            let kept = store.add_server_names(thread, &other).unwrap();
            assert_eq!(kept, named("tracker", "1"));
        }
        assert_eq!(store.server_names(thread).unwrap(), named("tracker", "1"));
        store.delete(thread, thread.created_ms()).unwrap();
        assert!(store.server_names(thread).unwrap().is_empty());
    }
}

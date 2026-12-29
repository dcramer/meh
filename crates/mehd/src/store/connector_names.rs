use super::{Result, Store};
use meh_proto::id::ThreadId;
use std::collections::BTreeMap;

pub const STEP: &str = "CREATE TABLE connector_names (
         thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
         name TEXT NOT NULL,
         leads TEXT NOT NULL,
         PRIMARY KEY (thread, name)
     ) STRICT, WITHOUT ROWID;";

pub type Names = BTreeMap<String, String>;

impl Store {
    pub fn connector_names(&self, thread: ThreadId) -> Result<Names> {
        let mut names = self
            .db
            .prepare_cached("SELECT name, leads FROM connector_names WHERE thread = ?1")?;
        let names = names.query_map([thread.to_string()], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(names.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_connector_names(&mut self, thread: ThreadId, names: &Names) -> Result<()> {
        let tx = self.db.transaction()?;
        for (name, leads) in names {
            tx.execute(
                "INSERT OR IGNORE INTO connector_names (thread, name, leads) VALUES (?1, ?2, ?3)",
                [&thread.to_string(), name, leads],
            )?;
        }
        Ok(tx.commit()?)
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
    fn a_thread_from_before_keeps_who_had_a_name_first_until_it_goes() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..17]).unwrap();
        let mut store = Store::of(db, None);
        let (thread, _) = with_thread(&mut store);
        let mut store = Store::prepare(store.db, None).unwrap();
        assert!(store.connector_names(thread).unwrap().is_empty());
        let had = |leads: &str| Names::from([("tracker".to_owned(), leads.to_owned())]);
        store.add_connector_names(thread, &had("first")).unwrap();
        store.add_connector_names(thread, &had("second")).unwrap();
        assert_eq!(store.connector_names(thread).unwrap(), had("first"));
        store.delete(thread, thread.created_ms()).unwrap();
        assert!(store.connector_names(thread).unwrap().is_empty());
    }
}

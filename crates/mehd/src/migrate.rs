use crate::update::trial;
use rusqlite::{Connection, Transaction, TransactionBehavior};
use std::path::Path;

pub type Failure = Box<dyn std::error::Error + Send + Sync>;

pub enum Step {
    Sql(&'static str),
    Code(fn(&Transaction) -> Result<(), Failure>),
}

impl Step {
    fn take(&self, tx: &Transaction) -> Result<(), Failure> {
        match self {
            Self::Sql(sql) => tx.execute_batch(sql)?,
            Self::Code(code) => code(tx)?,
        }
        if tx.is_autocommit() {
            return Err("it ended the transaction, which isn't its own".into());
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MigrateError {
    #[error("{0} was written by a newer mehd; update this one")]
    TooNew(String),
    #[error("{name} can't be brought up to date, at step {step}: {why}")]
    Step {
        name: String,
        step: usize,
        why: Failure,
    },
    #[error("bringing {0} up to date would leave rows that point at nothing")]
    Dangling(String),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

type Result<T, E = MigrateError> = std::result::Result<T, E>;

pub fn migrate(db: &mut Connection, path: Option<&Path>, steps: &[Step]) -> Result<()> {
    let name = path
        .and_then(Path::file_name)
        .map_or("the database".into(), |name| name.to_string_lossy());
    let done = steps_done(db, &name, steps)?;
    if done == steps.len() {
        return Ok(());
    }
    if let Some(path) = path
        && done > 0
    {
        trial::back_up(db, path)?;
    }
    let enforced: bool = db.pragma_query_value(None, "foreign_keys", |row| row.get(0))?;
    db.pragma_update(None, "foreign_keys", false)?;
    let ran = run(db, &name, steps);
    db.pragma_update(None, "foreign_keys", enforced)?;
    ran
}

pub fn look<T>(
    db: &mut Connection,
    name: &str,
    steps: &[Step],
    look: impl FnOnce(&Transaction) -> T,
) -> Result<T> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    take(&tx, name, steps)?;
    let seen = look(&tx);
    tx.rollback()?;
    Ok(seen)
}

pub fn is_new(db: &Connection) -> rusqlite::Result<bool> {
    let version = db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0));
    Ok(version? == 0)
}

fn steps_done(db: &Connection, name: &str, steps: &[Step]) -> Result<usize> {
    let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    usize::try_from(version)
        .ok()
        .filter(|done| *done <= steps.len())
        .ok_or_else(|| MigrateError::TooNew(name.to_owned()))
}

fn run(db: &mut Connection, name: &str, steps: &[Step]) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let done = take(&tx, name, steps)?;
    let dangling = "SELECT EXISTS (SELECT 1 FROM pragma_foreign_key_check)";
    if tx.query_row(dangling, [], |row| row.get(0))? {
        return Err(MigrateError::Dangling(name.to_owned()));
    }
    tx.pragma_update(None, "user_version", steps.len() as i64)?;
    tx.commit()?;
    if done > 0 {
        tracing::info!("brought {name} from version {done} to {}", steps.len());
    }
    Ok(())
}

fn take(tx: &Transaction, name: &str, steps: &[Step]) -> Result<usize> {
    let done = steps_done(tx, name, steps)?;
    for (at, step) in steps.iter().enumerate().skip(done) {
        step.take(tx).map_err(|why| MigrateError::Step {
            name: name.to_owned(),
            step: at + 1,
            why,
        })?;
    }
    Ok(done)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::update::trial::tests::kept;
    use sha2::{Digest, Sha256};
    use std::path::PathBuf;

    pub fn shapes(steps: &[Step]) -> Vec<String> {
        let mut db = Connection::open_in_memory().unwrap();
        let shape = |count| {
            migrate(&mut db, None, &steps[..count]).unwrap();
            let all = "SELECT coalesce(group_concat(sql, ';' ORDER BY type, name), '')
                       FROM sqlite_schema";
            let sql: String = db.query_row(all, [], |row| row.get(0)).unwrap();
            let hash = Sha256::digest(sql.split_whitespace().collect::<Vec<_>>().join(" "));
            hash.iter().take(4).map(|it| format!("{it:02x}")).collect()
        };
        (1..=steps.len()).map(shape).collect()
    }

    const LISTS: Step = Step::Sql(
        "CREATE TABLE lists (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
             CREATE TABLE items (
                 list INTEGER NOT NULL REFERENCES lists (id) ON DELETE CASCADE,
                 what TEXT NOT NULL
             );
             INSERT INTO lists VALUES (1, 'shopping');
             INSERT INTO items VALUES (1, 'bread');",
    );
    const NOTES: Step = Step::Sql("CREATE TABLE notes (said TEXT)");
    const REBUILD: Step = Step::Sql(
        "CREATE TABLE better (id INTEGER PRIMARY KEY, name TEXT NOT NULL, color TEXT);
             INSERT INTO better (id, name) SELECT id, name FROM lists;
             DROP TABLE lists;
             ALTER TABLE better RENAME TO lists;",
    );
    const LOSE_A_LIST: Step = Step::Sql("DELETE FROM lists");
    const FAIL: Step = Step::Code(|_| Err("out of luck".into()));
    const COMMIT: Step = Step::Sql("COMMIT");

    struct Folder(meh_testing::Folder);

    impl Folder {
        fn new() -> Self {
            Self(meh_testing::Folder::new())
        }

        fn db(&self) -> PathBuf {
            self.0.join("lists.db")
        }

        fn migrate(&self, steps: &[Step]) -> Result<Connection> {
            let mut db = Connection::open(self.db())?;
            db.pragma_update(None, "journal_mode", "WAL")?;
            db.pragma_update(None, "foreign_keys", true)?;
            migrate(&mut db, Some(&self.db()), steps).map(|()| db)
        }

        fn kept(&self) -> PathBuf {
            kept(&self.0, "lists.db")
        }
    }

    fn version(db: &Connection) -> i64 {
        db.pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap()
    }

    fn count(db: &Connection, table: &str) -> i64 {
        let count = format!("SELECT count(*) FROM {table}");
        db.query_row(&count, [], |row| row.get(0)).unwrap()
    }

    #[test]
    fn a_new_database_takes_every_step_and_an_old_one_only_whats_left() {
        let folder = Folder::new();
        let db = folder.migrate(&[LISTS]).unwrap();
        assert_eq!((version(&db), count(&db, "items")), (1, 1));
        assert!(!folder.kept().exists(), "a new one has nothing to keep");
        drop(db);

        let db = folder.migrate(&[LISTS, NOTES, REBUILD]).unwrap();
        assert_eq!((version(&db), count(&db, "notes")), (3, 0));
        assert_eq!(version(&Connection::open(folder.kept()).unwrap()), 1);
        drop(db);

        std::fs::remove_file(folder.kept()).unwrap();
        folder.migrate(&[LISTS, NOTES, REBUILD]).unwrap();
        assert!(!folder.kept().exists(), "nothing was left to do");
    }

    #[test]
    fn a_step_that_fails_takes_the_ones_before_it_back() {
        let folder = Folder::new();
        folder.migrate(&[LISTS]).unwrap();
        for _ in 0..2 {
            let error = folder.migrate(&[LISTS, NOTES, FAIL]).unwrap_err();
            assert_eq!(
                error.to_string(),
                "lists.db can't be brought up to date, at step 3: out of luck"
            );
            let kept = Connection::open(folder.kept()).unwrap();
            assert_eq!((version(&kept), count(&kept, "items")), (1, 1));
        }
        let db = folder.migrate(&[LISTS]).unwrap();
        assert_eq!((version(&db), count(&db, "items")), (1, 1));
        folder.migrate(&[LISTS, NOTES]).unwrap();
    }

    #[test]
    fn rebuilding_a_table_keeps_the_rows_that_point_at_it() {
        let folder = Folder::new();
        folder.migrate(&[LISTS]).unwrap();
        let db = folder.migrate(&[LISTS, REBUILD]).unwrap();
        assert_eq!(count(&db, "items"), 1);
        db.execute("DELETE FROM lists", []).unwrap();
        assert_eq!(count(&db, "items"), 0, "and still goes with it afterwards");
    }

    #[test]
    fn a_step_cant_leave_rows_that_point_at_nothing() {
        let folder = Folder::new();
        folder.migrate(&[LISTS]).unwrap();
        let error = folder.migrate(&[LISTS, LOSE_A_LIST]).unwrap_err();
        assert!(matches!(error, MigrateError::Dangling(_)));
        let db = folder.migrate(&[LISTS]).unwrap();
        assert_eq!((count(&db, "lists"), count(&db, "items")), (1, 1));
    }

    #[test]
    fn a_step_cant_end_the_transaction_early() {
        let folder = Folder::new();
        let error = folder.migrate(&[LISTS, COMMIT]).unwrap_err();
        assert!(matches!(error, MigrateError::Step { step: 2, .. }));
    }

    #[test]
    fn one_from_a_newer_mehd_is_left_alone() {
        let folder = Folder::new();
        folder.migrate(&[LISTS, NOTES]).unwrap();
        let error = folder.migrate(&[LISTS]).unwrap_err();
        assert_eq!(
            error.to_string(),
            "lists.db was written by a newer mehd; update this one"
        );
        assert!(!folder.kept().exists());
        assert_eq!(version(&folder.migrate(&[LISTS, NOTES]).unwrap()), 2);
    }

    #[test]
    fn two_that_open_it_at_once_take_each_step_once() {
        let folder = Folder::new();
        folder.migrate(&[LISTS]).unwrap();
        let folder = &folder;
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(move || {
                    let mut db = Connection::open(folder.db()).unwrap();
                    db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
                    run(&mut db, "lists.db", &[LISTS, NOTES]).unwrap();
                });
            }
        });
        assert_eq!(version(&folder.migrate(&[LISTS, NOTES]).unwrap()), 2);
    }
}

use crate::{disk_reserve::check_room, log_error, update::rollback};
use meh_link::icons::sum_of;
use rusqlite::{Connection, Transaction, TransactionBehavior};
use std::{io::ErrorKind, path::Path};

pub type Failure = Box<dyn std::error::Error + Send + Sync>;

#[derive(Debug)]
enum RunError {
    TooNew,
    Step { step: usize, why: Failure },
    Dangling,
    Sqlite(rusqlite::Error),
}

impl From<rusqlite::Error> for RunError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

fn user_version(db: &Connection) -> rusqlite::Result<i64> {
    db.pragma_query_value(None, "user_version", |row| row.get(0))
}

fn count_done(db: &Connection, total: usize) -> std::result::Result<usize, RunError> {
    let version = user_version(db)?;
    usize::try_from(version)
        .ok()
        .filter(|done| *done <= total)
        .ok_or(RunError::TooNew)
}

fn apply_steps(
    tx: &Transaction,
    total: usize,
    mut take: impl FnMut(&Transaction, usize) -> std::result::Result<(), Failure>,
) -> std::result::Result<usize, RunError> {
    let done = count_done(tx, total)?;
    for at in done..total {
        take(tx, at).map_err(|why| RunError::Step { step: at + 1, why })?;
        if tx.is_autocommit() {
            return Err(RunError::Step {
                step: at + 1,
                why: "it ended the transaction, which isn't its own".into(),
            });
        }
    }
    Ok(done)
}

fn check_foreign_keys(tx: &Transaction) -> std::result::Result<(), RunError> {
    let dangling = "SELECT EXISTS (SELECT 1 FROM pragma_foreign_key_check)";
    let has_dangling: bool = tx.query_row(dangling, [], |row| row.get(0))?;
    match has_dangling {
        true => Err(RunError::Dangling),
        false => Ok(()),
    }
}

fn with_foreign_keys_disabled<T, E>(
    db: &mut Connection,
    work: impl FnOnce(&mut Connection) -> std::result::Result<T, E>,
) -> std::result::Result<T, E>
where
    E: From<rusqlite::Error>,
{
    let enforced: bool = db.pragma_query_value(None, "foreign_keys", |row| row.get(0))?;
    db.pragma_update(None, "foreign_keys", false)?;
    let ran = work(db);
    let restored = db.pragma_update(None, "foreign_keys", enforced);
    match ran {
        Ok(value) => {
            restored?;
            Ok(value)
        }
        Err(error) => {
            let _ = restored;
            Err(error)
        }
    }
}

fn run_in_transaction<E>(
    db: &mut Connection,
    total: usize,
    prepare: impl FnOnce(&Transaction, usize) -> std::result::Result<(), E>,
    take: impl FnMut(&Transaction, usize) -> std::result::Result<(), Failure>,
) -> std::result::Result<usize, E>
where
    E: From<RunError> + From<rusqlite::Error>,
{
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let done = count_done(&tx, total)?;
    prepare(&tx, done)?;
    apply_steps(&tx, total, take)?;
    check_foreign_keys(&tx)?;
    tx.pragma_update(None, "user_version", total as i64)?;
    tx.commit()?;
    Ok(done)
}

pub enum Step {
    Sql(&'static str),
    Code(&'static str, fn(&Transaction) -> Result<(), Failure>),
    Rewrite(&'static str, fn(&Transaction) -> Result<(), Failure>),
    Saves(&'static [&'static str]),
}

#[macro_export]
macro_rules! code {
    ($does:path) => {
        $crate::migrate::Step::Code(stringify!($does), $does)
    };
}
#[macro_export]
macro_rules! rewrite {
    ($does:path) => {
        $crate::migrate::Step::Rewrite(stringify!($does), $does)
    };
}
pub use crate::{code, rewrite};

impl Step {
    pub fn does(&self) -> String {
        match self {
            Self::Sql(sql) => format!("sql {}", short_sum(sql)),
            Self::Code(does, _) => format!("code {does}"),
            Self::Rewrite(does, _) => format!("rewrite {does}"),
            Self::Saves(kinds) => format!("saves {}", kinds.join(",")),
        }
    }

    pub fn take(&self, tx: &Transaction) -> Result<(), Failure> {
        match self {
            Self::Sql(sql) => tx.execute_batch(sql)?,
            Self::Code(_, does) | Self::Rewrite(_, does) => does(tx)?,
            Self::Saves(kinds) => tracing::debug!("may save {kinds:?} from now on"),
        }
        if tx.is_autocommit() {
            return Err("it ended the transaction, which isn't its own".into());
        }
        Ok(())
    }
}

pub fn short_sum(sql: &str) -> String {
    let sql = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    sum_of(sql.as_bytes())[..8].to_owned()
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
    #[error(
        "the disk is too full to bring {name} up to date: it needs {megabytes} MB of free space"
    )]
    NoRoom { name: String, megabytes: u64 },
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
    let old = path.filter(|_| done > 0);
    let is_rewritten = steps[done..]
        .iter()
        .any(|step| matches!(step, Step::Rewrite(..)));
    if let Some(path) = old {
        if is_rewritten {
            find_room(db, path, &name)?;
        }
        rollback::back_up(db, path)?;
    }
    let ran = with_foreign_keys_disabled(db, |db| run(db, &name, steps));
    if old.is_some() && is_rewritten && ran.is_ok() {
        log_error("couldn't give back what a rewrite took", empty_the_log(db));
    }
    ran
}

fn empty_the_log(db: &Connection) -> rusqlite::Result<()> {
    db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
}

fn find_room(db: &Connection, path: &Path, name: &str) -> Result<()> {
    empty_the_log(db)?;
    can_grow(path, name, rollback::size_of(db)?)
}

fn can_grow(path: &Path, name: &str, size: u64) -> Result<()> {
    let copy = if rollback::has_backup(path) { 0 } else { size };
    let needed = copy + size * 5 / 2;
    match check_room(path.parent().unwrap_or(path), needed) {
        Err(error) if error.kind() == ErrorKind::StorageFull => Err(MigrateError::NoRoom {
            name: name.to_owned(),
            megabytes: needed.div_ceil(1_000_000),
        }),
        other => {
            other.map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()).into())
        }
    }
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
    Ok(user_version(db)? == 0)
}

fn map_run_error(name: &str, error: RunError) -> MigrateError {
    match error {
        RunError::TooNew => MigrateError::TooNew(name.to_owned()),
        RunError::Step { step, why } => MigrateError::Step {
            name: name.to_owned(),
            step,
            why,
        },
        RunError::Dangling => MigrateError::Dangling(name.to_owned()),
        RunError::Sqlite(error) => MigrateError::Sqlite(error),
    }
}

fn steps_done(db: &Connection, name: &str, steps: &[Step]) -> Result<usize> {
    count_done(db, steps.len()).map_err(|error| map_run_error(name, error))
}

fn run(db: &mut Connection, name: &str, steps: &[Step]) -> Result<()> {
    let done = run_in_transaction(db, steps.len(), |_, _| Ok(()), |tx, at| steps[at].take(tx))
        .map_err(|error| map_run_error(name, error))?;
    if done > 0 {
        tracing::info!("brought {name} from version {done} to {}", steps.len());
    }
    Ok(())
}

fn take(tx: &Transaction, name: &str, steps: &[Step]) -> Result<usize> {
    apply_steps(tx, steps.len(), |tx, at| steps[at].take(tx))
        .map_err(|error| map_run_error(name, error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::rollback::tests::kept;
    use std::path::PathBuf;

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
    const FAIL: Step = Step::Code("fail", |_| Err("out of luck".into()));
    const COMMIT: Step = Step::Sql("COMMIT");

    struct Folder(meh_testing::TestDir);

    impl Folder {
        fn new() -> Self {
            Self(meh_testing::TestDir::new())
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
    fn a_rewrite_that_wont_fit_isnt_begun() {
        let folder = Folder::new();
        let error = can_grow(&folder.db(), "lists.db", 1 << 60).unwrap_err();
        assert_eq!(
            error.to_string(),
            "the disk is too full to bring lists.db up to date: it needs 4035225266124 MB of free space"
        );
        can_grow(&folder.db(), "lists.db", 1).unwrap();
        folder.migrate(&[LISTS]).unwrap();
        let rewrite = Step::Rewrite("notes", |tx| {
            Ok(tx.execute_batch("CREATE TABLE notes (said TEXT)")?)
        });
        let db = folder.migrate(&[LISTS, rewrite]).unwrap();
        assert_eq!((version(&db), count(&db, "notes")), (2, 0));
        let log = std::fs::metadata(folder.0.join("lists.db-wal")).unwrap();
        assert_eq!(log.len(), 0, "and gives back what it took");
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

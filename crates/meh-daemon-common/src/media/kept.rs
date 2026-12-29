use super::Preview;
use crate::{log_error, now_ms, private};
use meh_proto::id::{BlobId, ThreadId};
use rusqlite::{Connection, OptionalExtension as _, Row, params};
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

const FILE: &str = "previews.db";
const MADE_BY: i64 = 2;
const WAITS: Duration = Duration::from_millis(500);
const MOST_BYTES: i64 = 256 * 1024 * 1024;
const AT_ONCE: i64 = 200;
const HOUR_MS: u64 = 60 * 60 * 1000;
const DAY_MS: u64 = 24 * HOUR_MS;
const TABLES: &str = "
    CREATE TABLE previews (
        mark TEXT PRIMARY KEY,
        blur TEXT,
        kind INTEGER NOT NULL,
        mime TEXT,
        bytes BLOB,
        used_ms INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE pictures (
        blob TEXT PRIMARY KEY,
        thread TEXT NOT NULL,
        mark TEXT NOT NULL
    ) STRICT;
    CREATE INDEX pictures_by_mark ON pictures (mark);";
const CANT_BE: i64 = 0;
const ITSELF: i64 = 1;
const SMALLER: i64 = 2;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    pub blur: Option<String>,
    pub preview: Option<Preview>,
}

pub struct Previews {
    db: Mutex<Option<Connection>>,
    seen: Mutex<String>,
}

impl Previews {
    pub fn beside(threads: &Path) -> Self {
        Self::of(opened(&threads.with_file_name(FILE)))
    }

    pub fn in_memory() -> Self {
        let db = Connection::open_in_memory().and_then(prepared);
        Self::of(log_error("couldn't keep previews", db))
    }

    pub fn none() -> Self {
        Self::of(None)
    }

    fn of(db: Option<Connection>) -> Self {
        Self {
            db: Mutex::new(db),
            seen: Mutex::default(),
        }
    }

    fn db(&self) -> MutexGuard<'_, Option<Connection>> {
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn with<T>(&self, work: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Option<T> {
        crate::blocking_mutex::block_in_place(|| {
            let db = self.db();
            log_error(
                "couldn't use the previews that are kept",
                work(db.as_ref()?),
            )
        })
    }

    pub fn can_keep(&self) -> bool {
        self.db().is_some()
    }

    pub fn is_in_a_message(&self, mark: &str) -> bool {
        let is_in = self.with(|db| {
            db.prepare_cached("SELECT EXISTS (SELECT 1 FROM pictures WHERE mark = ?1)")?
                .query_row([mark], |row| row.get(0))
        });
        is_in.unwrap_or(false)
    }

    pub fn of_mark(&self, mark: &str) -> Option<Kept> {
        self.with(|db| read(db, mark)).flatten()
    }

    pub fn of_blob(&self, blob: BlobId) -> Option<Kept> {
        let kept = self.with(|db| {
            let mark = db
                .prepare_cached("SELECT mark FROM pictures WHERE blob = ?1")?
                .query_row([blob.to_string()], |row| row.get::<_, String>(0))
                .optional()?;
            mark.map_or(Ok(None), |mark| read(db, &mark))
        });
        kept.flatten()
    }

    pub fn keeps(&self, mark: &str, kept: &Kept) {
        let (kind, mime, bytes) = match &kept.preview {
            None => (CANT_BE, None, None),
            Some(Preview::Itself) => (ITSELF, None, None),
            Some(Preview::Smaller { mime, bytes }) => (SMALLER, Some(mime), Some(bytes)),
        };
        self.with(|db| {
            db.prepare_cached(
                "INSERT OR REPLACE INTO previews
                 (mark, blur, kind, mime, bytes, used_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?
            .execute(params![
                mark,
                kept.blur,
                kind,
                mime,
                bytes,
                now_ms().cast_signed(),
            ])
        });
    }

    pub fn is_of(&self, thread: ThreadId, blob: BlobId, mark: &str) {
        self.with(|db| {
            db.prepare_cached(
                "INSERT OR REPLACE INTO pictures (blob, thread, mark) VALUES (?1, ?2, ?3)",
            )?
            .execute([&blob.to_string(), &thread.to_string(), mark])
        });
    }

    pub fn tidies(&self, is_there: impl Fn(ThreadId, BlobId) -> bool) {
        let after = self.seen.lock().unwrap().clone();
        let some = self.with(|db| {
            db.prepare_cached(
                "SELECT blob, thread FROM pictures WHERE blob > ?1 ORDER BY blob LIMIT ?2",
            )?
            .query_map(params![after, AT_ONCE], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?
            .collect::<rusqlite::Result<Vec<(String, String)>>>()
        });
        let some = some.unwrap_or_default();
        *self.seen.lock().unwrap() = match some.last() {
            Some((last, _)) if some.len() as i64 == AT_ONCE => last.clone(),
            _ => String::new(),
        };
        let is_gone = |(blob, thread): &&(String, String)| match (thread.parse(), blob.parse()) {
            (Ok(thread), Ok(blob)) => !is_there(thread, blob),
            _ => true,
        };
        let gone: Vec<_> = some.iter().filter(is_gone).collect();
        self.with(|db| {
            for (blob, _) in &gone {
                db.execute("DELETE FROM pictures WHERE blob = ?1", [blob])?;
            }
            let long_ago = now_ms().saturating_sub(HOUR_MS).cast_signed();
            db.execute(
                "DELETE FROM previews WHERE used_ms < ?1
                 AND NOT EXISTS (SELECT 1 FROM pictures WHERE pictures.mark = previews.mark)",
                [long_ago],
            )?;
            db.execute(
                "DELETE FROM previews WHERE mark IN (
                     SELECT mark FROM (
                         SELECT mark, sum(coalesce(length(bytes), 0))
                         OVER (ORDER BY used_ms DESC, mark) AS so_far FROM previews
                     ) WHERE so_far > ?1
                 )",
                [MOST_BYTES],
            )
        });
    }
}

fn read(db: &Connection, mark: &str) -> rusqlite::Result<Option<Kept>> {
    let kept = db
        .prepare_cached("SELECT blur, kind, mime, bytes, used_ms FROM previews WHERE mark = ?1")?
        .query_row([mark], |row| Ok((kept_in(row)?, row.get::<_, i64>(4)?)))
        .optional()?;
    let Some((kept, used)) = kept else {
        return Ok(None);
    };
    let now = now_ms();
    if used.cast_unsigned() + DAY_MS < now {
        db.execute(
            "UPDATE previews SET used_ms = ?2 WHERE mark = ?1",
            params![mark, now.cast_signed()],
        )?;
    }
    Ok(Some(kept))
}

fn kept_in(row: &Row) -> rusqlite::Result<Kept> {
    Ok(Kept {
        blur: row.get(0)?,
        preview: match row.get(1)? {
            ITSELF => Some(Preview::Itself),
            SMALLER => Some(Preview::Smaller {
                mime: row.get(2)?,
                bytes: row.get(3)?,
            }),
            _ => None,
        },
    })
}

fn opened(path: &Path) -> Option<Connection> {
    let opened = open(path).or_else(|_| {
        let mut files = private::beside(path).chain([path.to_owned()]);
        let gone = files.try_for_each(|file: PathBuf| private::remove(&file));
        log_error("couldn't begin the previews again", gone);
        open(path)
    });
    log_error("couldn't open the previews", opened)
}

fn open(path: &Path) -> rusqlite::Result<Connection> {
    let _ = private::keep_to_you(path);
    let db = Connection::open(path)?;
    db.busy_timeout(WAITS)?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    db.pragma_update(None, "synchronous", "NORMAL")?;
    prepared(db)
}

fn prepared(db: Connection) -> rusqlite::Result<Connection> {
    let made_by: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if made_by != MADE_BY {
        db.execute_batch(&format!(
            "BEGIN IMMEDIATE;
             DROP TABLE IF EXISTS previews;
             DROP TABLE IF EXISTS pictures;
             {TABLES}
             PRAGMA user_version = {MADE_BY};
             COMMIT;"
        ))?;
    }
    Ok(db)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn smaller(bytes: usize) -> Kept {
        Kept {
            blur: Some("blur".into()),
            preview: Some(Preview::Smaller {
                mime: "image/jpeg".into(),
                bytes: vec![7; bytes],
            }),
        }
    }

    #[test]
    fn a_picture_shown_twice_has_one_preview_and_it_goes_with_the_last() {
        let previews = Previews::in_memory();
        let (thread, one, other) = (ThreadId::made_at(1), BlobId::made_at(1), BlobId::made_at(2));
        previews.keeps("a", &smaller(9));
        previews.is_of(thread, one, "a");
        previews.is_of(thread, other, "a");
        assert_eq!(previews.of_blob(one), Some(smaller(9)));
        let ages = |previews: &Previews| {
            previews.with(|db| db.execute("UPDATE previews SET used_ms = 5", []));
        };
        ages(&previews);
        previews.tidies(|_, blob| blob == other);
        assert_eq!(previews.of_blob(one), None);
        assert_eq!(previews.of_blob(other), Some(smaller(9)));
        ages(&previews);
        previews.tidies(|_, _| false);
        assert_eq!(previews.of_mark("a"), None);
    }

    #[test]
    fn what_cant_be_made_is_remembered() {
        let previews = Previews::in_memory();
        previews.keeps("a", &Kept::default());
        assert_eq!(previews.of_mark("a"), Some(Kept::default()));
        previews.keeps(
            "b",
            &Kept {
                preview: Some(Preview::Itself),
                ..Kept::default()
            },
        );
        assert_eq!(
            previews.of_mark("b").unwrap().preview,
            Some(Preview::Itself)
        );
    }

    #[test]
    fn it_begins_again_when_its_damaged_or_from_another_version() {
        let home = meh_testing::TestDir::new();
        let threads = home.join("threads.db");
        let has = |mark: &str| Previews::beside(&threads).of_mark(mark).is_some();
        Previews::beside(&threads).keeps("a", &smaller(9));
        assert!(has("a"));
        let db = Connection::open(home.join(FILE)).unwrap();
        db.pragma_update(None, "user_version", MADE_BY + 1).unwrap();
        drop(db);
        assert!(!has("a"));
        std::fs::write(home.join(FILE), [9; 9000]).unwrap();
        Previews::beside(&threads).keeps("b", &smaller(9));
        assert!(has("b"));
    }
}

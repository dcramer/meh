use super::{
    Gateway, GatewayError, Result,
    store::{self, StoreError},
};
use crate::aside::Aside;
use meh_link::api::usage::{TurnUsed, UsageKept, Used};
use meh_proto::{
    event::Usage,
    id::{DeviceId, ProfileId},
    quota::Reading,
};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    str::FromStr,
};

const MOST_PERIODS: usize = 400;
const MOST_AT_ONCE: u64 = 1 << 50;
const READINGS_APART_MS: u64 = 15 * 60 * 1000;
const READINGS_KEPT_MS: u64 = 31 * 24 * 60 * 60 * 1000;

pub(super) const TABLES: &str = "CREATE TABLE used_from (
         id INTEGER PRIMARY KEY,
         worker TEXT NOT NULL,
         ledger TEXT NOT NULL,
         had INTEGER NOT NULL,
         UNIQUE (worker, ledger)
     ) STRICT;
     CREATE TABLE used (
         ended_ms INTEGER NOT NULL,
         source INTEGER NOT NULL REFERENCES used_from (id),
         number INTEGER NOT NULL,
         model TEXT NOT NULL,
         effort TEXT,
         thread TEXT NOT NULL,
         seq INTEGER NOT NULL,
         project TEXT NOT NULL,
         profile TEXT NOT NULL,
         began_ms INTEGER NOT NULL,
         ended TEXT NOT NULL,
         input INTEGER NOT NULL,
         output INTEGER NOT NULL,
         cache_read INTEGER NOT NULL,
         cache_write INTEGER NOT NULL,
         cost_micros INTEGER,
         PRIMARY KEY (ended_ms, source, number, model)
     ) STRICT, WITHOUT ROWID;
     CREATE TABLE readings (
         profile TEXT NOT NULL,
         \"limit\" TEXT NOT NULL,
         \"window\" TEXT NOT NULL,
         as_of_ms INTEGER NOT NULL,
         used_percent REAL NOT NULL,
         resets_at_ms INTEGER,
         PRIMARY KEY (profile, \"limit\", \"window\", as_of_ms)
     ) STRICT, WITHOUT ROWID;";

pub(super) struct Book(Aside<Connection>);

type Kept<T> = std::result::Result<T, StoreError>;

impl Book {
    pub fn open(path: &Path) -> Kept<Self> {
        Ok(Self(Aside::new(store::open(path, "NORMAL")?)))
    }

    pub fn take(&self, worker: DeviceId, ledger: &str, turns: &[TurnUsed]) -> Kept<u64> {
        self.0.with(|db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let its = params![worker.to_string(), ledger];
            tx.execute(
                "INSERT OR IGNORE INTO used_from (worker, ledger, had) VALUES (?1, ?2, 0)",
                its,
            )?;
            let (source, had): (i64, i64) = tx.query_row(
                "SELECT id, had FROM used_from WHERE worker = ?1 AND ledger = ?2",
                its,
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let mut had = had as u64;
            for turn in turns {
                if turn.number > had {
                    write(&tx, source, turn)?;
                    had = turn.number;
                }
            }
            tx.execute(
                "UPDATE used_from SET had = ?2 WHERE id = ?1",
                [source, had as i64],
            )?;
            tx.commit()?;
            Ok(had)
        })
    }

    pub fn used(&self, starts: &[u64]) -> Kept<Vec<Used>> {
        self.0.with(|db| {
            let mut query = db.prepare_cached(
                "SELECT thread, project, profile, sum(input), sum(output), sum(cache_read),
                     sum(cache_write), sum(cost_micros)
                 FROM used WHERE ended_ms >= ?1 AND ended_ms < ?2
                 GROUP BY thread, project, profile",
            )?;
            let ends = starts.iter().skip(1).map(|start| capped(*start));
            let ends = ends.chain([i64::MAX]);
            let mut found = vec![];
            for (start, end) in starts.iter().zip(ends) {
                let mut rows = query.query([capped(*start), end])?;
                while let Some(row) = rows.next()? {
                    found.push(Used {
                        since_ms: *start,
                        thread: id(row, 0)?,
                        project: id(row, 1)?,
                        profile: id(row, 2)?,
                        usage: Usage {
                            input: count(row, 3)?,
                            output: count(row, 4)?,
                            cache_read: count(row, 5)?,
                            cache_write: count(row, 6)?,
                            cost_micros: row.get::<_, Option<i64>>(7)?.map(|it| it as u64),
                        },
                    });
                }
            }
            Ok(found)
        })
    }

    pub fn devices(&self) -> Kept<BTreeSet<DeviceId>> {
        self.0.with(|db| {
            let mut query = db.prepare_cached("SELECT DISTINCT worker FROM used_from")?;
            let mut rows = query.query([])?;
            let mut found = BTreeSet::new();
            while let Some(row) = rows.next()? {
                found.insert(id(row, 0)?);
            }
            Ok(found)
        })
    }

    pub fn read(&self, profile: ProfileId, readings: &[Reading]) -> Kept<()> {
        self.0.with(|db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let profile = profile.to_string();
            for reading in readings {
                let last: Option<i64> = tx
                    .prepare_cached(
                        "SELECT as_of_ms FROM readings
                         WHERE profile = ?1 AND \"limit\" = ?2 AND \"window\" = ?3
                         ORDER BY as_of_ms DESC LIMIT 1",
                    )?
                    .query_row([&profile, &reading.limit, &reading.window], |row| {
                        row.get(0)
                    })
                    .optional()?;
                let is_soon =
                    last.is_some_and(|last| reading.as_of_ms < last as u64 + READINGS_APART_MS);
                if is_soon {
                    continue;
                }
                tx.prepare_cached("INSERT INTO readings VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?
                    .execute(params![
                        profile,
                        reading.limit,
                        reading.window,
                        capped(reading.as_of_ms),
                        reading.used_percent,
                        reading.resets_at_ms.map(capped),
                    ])?;
                tx.execute(
                    "DELETE FROM readings
                     WHERE profile = ?1 AND \"limit\" = ?2 AND \"window\" = ?3 AND as_of_ms < ?4",
                    params![
                        profile,
                        reading.limit,
                        reading.window,
                        capped(reading.as_of_ms.saturating_sub(READINGS_KEPT_MS)),
                    ],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn readings(&self, since_ms: u64) -> Kept<BTreeMap<ProfileId, Vec<Reading>>> {
        self.0.with(|db| {
            let mut query = db.prepare_cached(
                "SELECT profile, \"limit\", \"window\", as_of_ms, used_percent, resets_at_ms
                 FROM readings WHERE as_of_ms >= ?1 ORDER BY as_of_ms",
            )?;
            let mut rows = query.query([capped(since_ms)])?;
            let mut found: BTreeMap<_, Vec<_>> = BTreeMap::new();
            while let Some(row) = rows.next()? {
                found.entry(id(row, 0)?).or_default().push(Reading {
                    limit: row.get(1)?,
                    window: row.get(2)?,
                    as_of_ms: count(row, 3)?,
                    used_percent: row.get(4)?,
                    resets_at_ms: row.get::<_, Option<i64>>(5)?.map(|it| it as u64),
                });
            }
            Ok(found)
        })
    }
}

fn write(db: &Connection, source: i64, turn: &TurnUsed) -> rusqlite::Result<()> {
    let mut insert = db.prepare_cached(
        "INSERT INTO used (ended_ms, source, number, model, effort, thread, seq, project, profile,
             began_ms, ended, input, output, cache_read, cache_write, cost_micros)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
    )?;
    for (model, usage) in turn.by_model() {
        insert.execute(params![
            capped(turn.ended_ms),
            source,
            capped(turn.number),
            model,
            turn.choice.effort,
            turn.thread.to_string(),
            capped(turn.seq),
            turn.project.to_string(),
            turn.profile.to_string(),
            capped(turn.began_ms),
            turn.end.to_string(),
            capped(usage.input),
            capped(usage.output),
            capped(usage.cache_read),
            capped(usage.cache_write),
            usage.cost_micros.map(capped),
        ])?;
    }
    Ok(())
}

fn capped(count: u64) -> i64 {
    count.min(MOST_AT_ONCE) as i64
}

fn count(row: &Row, at: usize) -> rusqlite::Result<u64> {
    row.get::<_, i64>(at).map(|count| count as u64)
}

fn id<T: FromStr>(row: &Row, at: usize) -> Kept<T> {
    store::id(&row.get::<_, String>(at)?)
}

impl Gateway {
    pub fn usage(&self, starts: &[u64]) -> Result<UsageKept> {
        let is_in_order = starts.is_sorted_by(|one, next| one < next);
        let Some(first) = starts.first().filter(|_| is_in_order) else {
            let why = "since needs the start of each period, in order";
            return Err(GatewayError::Unreadable(why.into()));
        };
        if starts.len() > MOST_PERIODS {
            return Err(GatewayError::TooLarge);
        }
        let book = &self.0.usage;
        Ok(UsageKept {
            used: book.used(starts)?,
            devices: book.devices()?,
            readings: book.readings(*first)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::store::Store;
    use meh_link::api::usage::Ended;
    use meh_proto::{
        event::ModelChoice,
        id::{ProjectId, ThreadId},
        tally::Tally,
    };
    use std::path::PathBuf;

    struct Bench {
        folder: PathBuf,
        book: Book,
        its: (ThreadId, ProjectId, ProfileId),
    }

    impl Bench {
        fn new() -> Self {
            let name = format!("meh-usage-{:x}", rand::random::<u64>());
            let folder = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&folder).unwrap();
            let path = folder.join("gateway.db");
            drop(Store::open(&path).unwrap());
            let book = Book::open(&path).unwrap();
            let its = (
                ThreadId::made_at(1),
                ProjectId::made_at(1),
                ProfileId::made_at(1),
            );
            Self { folder, book, its }
        }

        fn turn(&self, number: u64, ended_ms: u64, usage: impl Into<Tally>) -> TurnUsed {
            TurnUsed {
                number,
                thread: self.its.0,
                seq: number * 10,
                project: self.its.1,
                profile: self.its.2,
                choice: ModelChoice {
                    model: "opus".into(),
                    effort: None,
                },
                began_ms: ended_ms - 1,
                ended_ms,
                end: Ended::Finished,
                usage: usage.into(),
            }
        }

        fn outputs(&self, starts: &[u64]) -> Vec<(u64, u64)> {
            let used = self.book.used(starts).unwrap().into_iter();
            used.map(|it| (it.since_ms, it.usage.output)).collect()
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    fn output(output: u64) -> Usage {
        Usage {
            output,
            ..Usage::default()
        }
    }

    #[test]
    fn a_turn_counts_once_however_often_its_sent() {
        let bench = Bench::new();
        let (one, other) = (DeviceId::made_at(1), DeviceId::made_at(2));
        let turns = [bench.turn(1, 10, output(5)), bench.turn(2, 20, output(7))];
        assert_eq!(bench.book.take(one, "a", &[]).unwrap(), 0);
        assert_eq!(bench.book.take(one, "a", &turns[..1]).unwrap(), 1);
        for _ in 0..2 {
            assert_eq!(bench.book.take(one, "a", &turns).unwrap(), 2);
        }
        assert_eq!(bench.book.take(one, "a", &[]).unwrap(), 2);
        assert_eq!(bench.outputs(&[0]), [(0, 12)]);

        let again = "its database began again";
        assert_eq!(
            bench.book.take(one, "b", &turns[..1]).unwrap(),
            1,
            "{again}"
        );
        assert_eq!(bench.book.take(other, "a", &turns[..1]).unwrap(), 1);
        assert_eq!(bench.outputs(&[0]), [(0, 22)]);
        assert_eq!(bench.book.devices().unwrap(), [one, other].into());
    }

    #[test]
    fn each_period_runs_until_the_next_and_the_last_has_no_end() {
        let bench = Bench::new();
        let turns = [
            bench.turn(1, 9, output(1)),
            bench.turn(2, 10, output(2)),
            bench.turn(3, 19, output(4)),
            bench.turn(4, 20, output(8)),
            bench.turn(5, 99, output(16)),
        ];
        bench.book.take(DeviceId::made_at(1), "a", &turns).unwrap();
        assert_eq!(bench.outputs(&[10, 20]), [(10, 6), (20, 24)]);
        assert_eq!(bench.outputs(&[100]), []);
    }

    #[test]
    fn each_model_is_kept_and_they_add_up_to_the_turn() {
        let bench = Bench::new();
        let tally = Tally {
            all: Usage {
                cost_micros: Some(30),
                ..output(12)
            },
            by_model: BTreeMap::from([
                (
                    "big".into(),
                    Usage {
                        cost_micros: Some(30),
                        ..output(10)
                    },
                ),
                ("small".into(), output(2)),
            ]),
        };
        let turns = [bench.turn(1, 10, tally), bench.turn(2, 11, output(3))];
        bench.book.take(DeviceId::made_at(1), "a", &turns).unwrap();
        let used = bench.book.used(&[0]).unwrap();
        assert_eq!(
            (used[0].usage.output, used[0].usage.cost_micros),
            (15, Some(30))
        );
        let models: Vec<(String, i64)> = bench.book.0.with(|db| {
            let mut query = db.prepare("SELECT model, output FROM used").unwrap();
            let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
            rows.unwrap().map(std::result::Result::unwrap).collect()
        });
        let expected = [("big", 10), ("small", 2), ("opus", 3)];
        assert_eq!(
            models,
            expected.map(|(model, used)| (model.to_owned(), used))
        );
    }

    #[test]
    fn a_number_that_cant_be_right_doesnt_break_the_rest() {
        let bench = Bench::new();
        let turns = [
            bench.turn(1, 10, output(u64::MAX)),
            bench.turn(2, 10, output(u64::MAX)),
        ];
        bench.book.take(DeviceId::made_at(1), "a", &turns).unwrap();
        assert_eq!(bench.outputs(&[0]), [(0, 2 * MOST_AT_ONCE)]);
    }

    #[test]
    fn readings_are_kept_a_while_and_not_all_of_them() {
        let bench = Bench::new();
        let profile = ProfileId::made_at(1);
        let reading = |as_of_ms, window: &str| Reading {
            limit: "claude".into(),
            window: window.into(),
            used_percent: 20.,
            resets_at_ms: None,
            as_of_ms,
        };
        for minute in [0, 5, 14, 15, 40] {
            let at = minute * 60 * 1000;
            let both = [reading(at, "5-hour"), reading(at, "week")];
            bench.book.read(profile, &both).unwrap();
        }
        let times = |since| {
            let kept = bench.book.readings(since).unwrap();
            let kept = kept.into_values().flatten();
            let kept = kept.filter(|reading| reading.window == "week");
            let times = kept.map(|reading| reading.as_of_ms / 60 / 1000);
            times.collect::<Vec<_>>()
        };
        assert_eq!(times(0), [0, 15, 40]);
        assert_eq!(times(16 * 60 * 1000), [40]);
        let later = READINGS_KEPT_MS + 20 * 60 * 1000;
        bench.book.read(profile, &[reading(later, "week")]).unwrap();
        assert_eq!(times(0), [40, later / 60 / 1000]);
    }
}

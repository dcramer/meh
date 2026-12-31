mod activity;
mod requests;
mod time;

use crate::{
    Result, Step, StoreError,
    base::db::{self, Stored as Kept},
};
use meh_daemon_common::{blocking_mutex::BlockingMutex, target_columns};
use meh_link::api::{
    Families,
    usage::{TurnUsed, Used},
};
use meh_proto::{
    event::Usage,
    id::{DeviceId, ProfileId, ThreadId},
    quota::Reading,
    thread::{ActiveTurn, ThreadTarget},
};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params, types::ValueRef};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::Path,
    str::FromStr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

pub use activity::{BLOCKED, FACTS, Knows};
pub use requests::routes;
#[cfg(test)]
pub use requests::{get_activity, get_usage};
use time::Past;

const MOST_AT_ONCE: u64 = 1 << 50;
const READINGS_APART_MS: u64 = 15 * 60 * 1000;
const READINGS_KEPT_MS: u64 = 31 * 24 * 60 * 60 * 1000;

pub const TABLES: &str = "CREATE TABLE used_from (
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

pub const EACH_TURN_ONCE: &str = "CREATE TABLE each_used (
         ended_ms INTEGER NOT NULL,
         thread TEXT NOT NULL,
         seq INTEGER NOT NULL,
         model TEXT NOT NULL,
         chose TEXT NOT NULL,
         effort TEXT,
         parent TEXT,
         source INTEGER NOT NULL REFERENCES used_from (id),
         project TEXT NOT NULL,
         profile TEXT NOT NULL,
         began_ms INTEGER NOT NULL,
         ended TEXT NOT NULL,
         input INTEGER NOT NULL,
         output INTEGER NOT NULL,
         cache_read INTEGER NOT NULL,
         cache_write INTEGER NOT NULL,
         cost_micros INTEGER,
         PRIMARY KEY (ended_ms, thread, seq, model)
     ) STRICT, WITHOUT ROWID;
     INSERT OR REPLACE INTO each_used
         SELECT ended_ms, thread, seq, model, model, effort, NULL, source, project, profile,
             began_ms, ended, input, output, cache_read, cache_write, cost_micros
         FROM used ORDER BY source, number;
     DROP TABLE used;
     ALTER TABLE each_used RENAME TO used;
     CREATE INDEX used_by_turn ON used (thread, seq);
     CREATE INDEX used_by_parent ON used (parent) WHERE parent IS NOT NULL;";

pub const RESTS: &str = "ALTER TABLE used ADD COLUMN by_itself INTEGER NOT NULL DEFAULT 0;
     ALTER TABLE used ADD COLUMN rests TEXT NOT NULL DEFAULT '[]';
     UPDATE used_from SET had = 0;";

pub const TARGETS: &str = "CREATE TABLE used_with_targets (
         ended_ms INTEGER NOT NULL,
         thread TEXT NOT NULL,
         seq INTEGER NOT NULL,
         model TEXT NOT NULL,
         chose TEXT NOT NULL,
         effort TEXT,
         parent TEXT,
         source INTEGER NOT NULL REFERENCES used_from (id),
         project TEXT,
         space TEXT,
         chat TEXT,
         profile TEXT NOT NULL,
         began_ms INTEGER NOT NULL,
         ended TEXT NOT NULL,
         input INTEGER NOT NULL,
         output INTEGER NOT NULL,
         cache_read INTEGER NOT NULL,
         cache_write INTEGER NOT NULL,
         cost_micros INTEGER,
         by_itself INTEGER NOT NULL DEFAULT 0,
         rests TEXT NOT NULL DEFAULT '[]',
         work_ms INTEGER,
         pull_request INTEGER,
         messages INTEGER,
         steps INTEGER,
         failed INTEGER,
         compacted INTEGER,
         asked INTEGER,
         commits INTEGER,
         added INTEGER,
         removed INTEGER,
         was_blocked INTEGER,
         PRIMARY KEY (ended_ms, thread, seq, model)
     ) STRICT, WITHOUT ROWID;
     INSERT INTO used_with_targets
         SELECT ended_ms, thread, seq, model, chose, effort, parent, source, project, NULL,
             NULL, profile, began_ms, ended, input, output, cache_read, cache_write, cost_micros,
             by_itself, rests, work_ms, pull_request, messages, steps, failed, compacted, asked,
             commits, added, removed, was_blocked
         FROM used;
     DROP TABLE used;
     ALTER TABLE used_with_targets RENAME TO used;
     CREATE INDEX used_by_turn ON used (thread, seq);
     CREATE INDEX used_by_parent ON used (parent) WHERE parent IS NOT NULL;";

pub type Parents = HashMap<ThreadId, Option<ThreadId>>;

fn latest_parents(db: &Connection, now: &Parents) -> Kept<HashMap<ThreadId, ThreadId>> {
    let mut query = db.prepare_cached("SELECT DISTINCT thread FROM used")?;
    let mut last = db.prepare_cached(
        "SELECT parent FROM used WHERE thread = ?1 ORDER BY seq DESC, ended_ms DESC LIMIT 1",
    )?;
    let now_below = now
        .iter()
        .filter_map(|(id, parent)| Some((*id, (*parent)?)));
    let mut found: HashMap<_, _> = now_below.collect();
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let thread: Option<ThreadId> = db::unless_unread("used", id(row, 0))?;
        let Some(thread) = thread.filter(|id| !now.contains_key(id)) else {
            continue;
        };
        let mut last = last.query([thread.to_string()])?;
        let Some(row) = last.next()? else { continue };
        if !matches!(row.get_ref(0)?, ValueRef::Null) {
            let parent: Option<ThreadId> = db::unless_unread("used", id(row, 0))?;
            found.extend(parent.map(|parent| (thread, parent)));
        }
    }
    Ok(found)
}

#[derive(Clone)]
pub struct Book {
    writes: Arc<BlockingMutex<Connection>>,
    reads: Arc<BlockingMutex<Connection>>,
    adds_up: Arc<BlockingMutex<Connection>>,
    version: Arc<AtomicU64>,
}

impl Book {
    pub fn open(path: &Path) -> Kept<Self> {
        Ok(Self {
            writes: Arc::new(BlockingMutex::new(db::open(path, "NORMAL")?)),
            reads: Arc::new(BlockingMutex::new(db::open(path, "NORMAL")?)),
            adds_up: Arc::new(BlockingMutex::new(db::open(path, "NORMAL")?)),
            version: Arc::new(AtomicU64::new(0)),
        })
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::SeqCst)
    }

    pub fn take(&self, worker: DeviceId, ledger: &str, turns: &[TurnUsed]) -> Kept<u64> {
        self.writes.with(|db| {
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
            let mut changed = false;
            for turn in turns {
                if turn.number > had {
                    replace(&tx, source, turn)?;
                    had = turn.number;
                    changed = true;
                }
            }
            tx.execute(
                "UPDATE used_from SET had = ?2 WHERE id = ?1",
                [source, had as i64],
            )?;
            tx.commit()?;
            if changed {
                self.version.fetch_add(1, Ordering::SeqCst);
            }
            Ok(had)
        })
    }

    pub fn replace_device(&self, db: &Connection, old: DeviceId, new: DeviceId) -> Kept<()> {
        if old == new {
            return Ok(());
        }
        let (old, new) = (old.to_string(), new.to_string());
        let sources: Vec<(i64, String, i64)> = db
            .prepare_cached("SELECT id, ledger, had FROM used_from WHERE worker = ?1 ORDER BY id")?
            .query_map([&old], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let changed = !sources.is_empty();
        for (source, ledger, had) in sources {
            let existing: Option<(i64, i64)> = db
                .prepare_cached("SELECT id, had FROM used_from WHERE worker = ?1 AND ledger = ?2")?
                .query_row(params![&new, &ledger], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()?;
            match existing {
                Some((target, target_had)) => {
                    db.prepare_cached("UPDATE used SET source = ?1 WHERE source = ?2")?
                        .execute(params![target, source])?;
                    let had = had.max(target_had);
                    db.prepare_cached("UPDATE used_from SET had = ?1 WHERE id = ?2")?
                        .execute(params![had, target])?;
                    db.prepare_cached("DELETE FROM used_from WHERE id = ?1")?
                        .execute([source])?;
                }
                None => {
                    db.prepare_cached("UPDATE used_from SET worker = ?1 WHERE id = ?2")?
                        .execute(params![&new, source])?;
                }
            }
        }
        if changed {
            self.version.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }

    pub fn not_yet(&self, mut turns: Vec<TurnUsed>) -> Kept<Vec<TurnUsed>> {
        self.reads.with(|db| {
            let mut query =
                db.prepare_cached("SELECT 1 FROM used WHERE thread = ?1 AND seq = ?2 LIMIT 1")?;
            let mut known = vec![];
            for turn in &turns {
                known.push(query.exists(params![turn.thread.to_string(), capped(turn.seq)])?);
            }
            let mut known = known.into_iter();
            turns.retain(|_| known.next() == Some(false));
            Ok(turns)
        })
    }

    pub fn used(&self, starts: &[u64]) -> Kept<Vec<Used>> {
        self.reads.with(|db| {
            let mut query = db.prepare_cached(
                "SELECT sum(input), sum(output), sum(cache_read), sum(cache_write),
                     sum(cost_micros),
                     coalesce(sum(CASE WHEN cost_micros IS NOT NULL
                         THEN input + output + cache_read + cache_write ELSE 0 END), 0),
                     thread, profile, project, space, chat
                 FROM used WHERE ended_ms >= ?1 AND ended_ms < ?2
                 GROUP BY thread, project, space, chat, profile",
            )?;
            let ends = starts.iter().skip(1).map(|start| capped(*start));
            let ends = ends.chain([i64::MAX]);
            let mut found = vec![];
            for (start, end) in starts.iter().zip(ends) {
                let mut rows = query.query([capped(*start), end])?;
                while let Some(row) = rows.next()? {
                    let used = || {
                        Ok(Used {
                            since_ms: *start,
                            thread: id(row, 6)?,
                            target: target(row, 8)?,
                            profile: id(row, 7)?,
                            usage: usage(row)?,
                            priced_tokens: Some(count(row, 5)?),
                        })
                    };
                    found.extend(db::unless_unread("used", used())?);
                }
            }
            Ok(found)
        })
    }

    #[cfg(test)]
    pub fn turns(&self, thread: ThreadId) -> Kept<Vec<Usage>> {
        let turns = self.turns_with_priced(thread)?;
        Ok(turns.into_iter().map(|(usage, _)| usage).collect())
    }

    pub fn turns_with_priced(&self, thread: ThreadId) -> Kept<Vec<(Usage, u64)>> {
        self.reads.with(|db| {
            let mut query = db.prepare_cached(
                "SELECT sum(input), sum(output), sum(cache_read), sum(cache_write),
                     sum(cost_micros),
                     coalesce(sum(CASE WHEN cost_micros IS NOT NULL
                         THEN input + output + cache_read + cache_write ELSE 0 END), 0)
                 FROM used WHERE thread = ?1 GROUP BY seq ORDER BY seq",
            )?;
            let mut rows = query.query([thread.to_string()])?;
            let mut turns = vec![];
            while let Some(row) = rows.next()? {
                let usage = usage(row)?;
                let priced = count(row, 5)?;
                turns.push((usage, priced));
            }
            Ok(turns)
        })
    }

    pub fn below(&self, thread: ThreadId, now: &Parents) -> Kept<Vec<ThreadId>> {
        let parents = self.reads.with(|db| latest_parents(db, now))?;
        let parents = parents.into_iter().map(|(id, parent)| (id, Some(parent)));
        Ok(Families::new(parents).below(thread))
    }

    #[cfg(test)]
    pub fn by_profile(&self, threads: &[ThreadId]) -> Kept<BTreeMap<ProfileId, Usage>> {
        let found = self.by_profile_with_priced(threads)?;
        Ok(found
            .into_iter()
            .map(|(profile, (usage, _))| (profile, usage))
            .collect())
    }

    pub fn by_profile_with_priced(
        &self,
        threads: &[ThreadId],
    ) -> Kept<BTreeMap<ProfileId, (Usage, u64)>> {
        self.reads.with(|db| {
            let mut query = db.prepare_cached(
                "SELECT sum(input), sum(output), sum(cache_read), sum(cache_write),
                     sum(cost_micros),
                     coalesce(sum(CASE WHEN cost_micros IS NOT NULL
                         THEN input + output + cache_read + cache_write ELSE 0 END), 0),
                     profile
                 FROM used WHERE thread IN (SELECT value FROM json_each(?1))
                 GROUP BY profile",
            )?;
            let mut rows = query.query([db::json(&threads)])?;
            let mut found = BTreeMap::new();
            while let Some(row) = rows.next()? {
                let profile = db::unless_unread("used", id(row, 6))?;
                found.extend(profile.zip(Some((usage(row)?, count(row, 5)?))));
            }
            Ok(found)
        })
    }

    #[cfg(test)]
    pub fn by_thread(&self, threads: &[ThreadId]) -> Kept<Vec<(ThreadId, Usage)>> {
        let found = self.by_thread_with_priced(threads)?;
        Ok(found
            .into_iter()
            .map(|(thread, usage, _)| (thread, usage))
            .collect())
    }

    pub fn by_thread_with_priced(&self, threads: &[ThreadId]) -> Kept<Vec<(ThreadId, Usage, u64)>> {
        self.reads.with(|db| {
            let mut query = db.prepare_cached(
                "SELECT sum(input), sum(output), sum(cache_read), sum(cache_write),
                     sum(cost_micros),
                     coalesce(sum(CASE WHEN cost_micros IS NOT NULL
                         THEN input + output + cache_read + cache_write ELSE 0 END), 0),
                     thread
                 FROM used WHERE thread IN (SELECT value FROM json_each(?1))
                 GROUP BY thread",
            )?;
            let mut rows = query.query([db::json(&threads)])?;
            let mut found = vec![];
            while let Some(row) = rows.next()? {
                let thread = db::unless_unread("used", id(row, 6))?;
                if let Some(thread) = thread {
                    found.push((thread, usage(row)?, count(row, 5)?));
                }
            }
            Ok(found)
        })
    }

    pub fn past_turns(&self, threads: &[ThreadId]) -> Kept<Vec<Past>> {
        let turns = "SELECT thread, began_ms, ended_ms, by_itself, rests
             FROM used WHERE thread IN (SELECT value FROM json_each(?1))
             GROUP BY thread, seq ORDER BY ended_ms";
        type Turn = (String, i64, i64, bool, String);
        let past = |(thread, began_ms, ended_ms, by_itself, rests): Turn| {
            Ok(Past {
                thread: db::id(&thread)?,
                ended_ms: ended_ms as u64,
                turn: ActiveTurn {
                    began_ms: began_ms as u64,
                    by_itself,
                    rests: db::parse(&rests)?,
                },
            })
        };
        self.reads
            .with(|db| db::those_read(db, "used", turns, [db::json(&threads)], past))
    }

    pub fn devices(&self) -> Kept<BTreeSet<DeviceId>> {
        let devices = "SELECT DISTINCT worker FROM used_from";
        let read = |(worker,): (String,)| db::id(&worker);
        self.reads
            .with(|db| db::those_read(db, "used_from", devices, [], read))
    }

    pub fn read(&self, profile: ProfileId, readings: &[Reading]) -> Kept<()> {
        self.writes.with(|db| {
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
                tx.prepare_cached(
                    "INSERT INTO readings SELECT ?1, ?2, ?3, ?4, ?5, ?6 WHERE NOT EXISTS (
                         SELECT 1 FROM gone WHERE kind = 'profile' AND id = ?1)",
                )?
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
        self.reads.with(|db| {
            let mut query = db.prepare_cached(
                "SELECT profile, \"limit\", \"window\", as_of_ms, used_percent, resets_at_ms
                 FROM readings WHERE as_of_ms >= ?1 ORDER BY as_of_ms",
            )?;
            let mut rows = query.query([capped(since_ms)])?;
            let mut found: BTreeMap<_, Vec<_>> = BTreeMap::new();
            while let Some(row) = rows.next()? {
                let Some(profile) = db::unless_unread("readings", id(row, 0))? else {
                    continue;
                };
                found.entry(profile).or_default().push(Reading {
                    name: None,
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

pub fn forget(step: &Step, profiles: &[ProfileId]) -> Result<()> {
    for profile in profiles {
        let forget = "DELETE FROM readings WHERE profile = ?1";
        let done = step.tx().execute(forget, [profile.to_string()]);
        done.map_err(StoreError::from)?;
    }
    Ok(())
}

fn replace(db: &Connection, source: i64, turn: &TurnUsed) -> rusqlite::Result<()> {
    let thread = turn.thread.to_string();
    let facts = activity::facts_of(db, turn)?;
    db.prepare_cached("DELETE FROM used WHERE thread = ?1 AND seq = ?2")?
        .execute(params![thread, capped(turn.seq)])?;
    let mut insert = db.prepare_cached(
        "INSERT INTO used (ended_ms, thread, seq, model, chose, effort, parent, source, project,
             space, chat, profile, began_ms, ended, input, output, cache_read, cache_write,
             cost_micros, by_itself, rests)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
             ?18, ?19, ?20, ?21)",
    )?;
    let [project, space, chat] = target_columns::write(turn.target);
    for (model, usage) in turn.by_model() {
        insert.execute(params![
            capped(turn.ended_ms),
            thread,
            capped(turn.seq),
            model.unwrap_or_default(),
            turn.choice.model,
            turn.choice.effort,
            turn.parent.map(|parent| parent.to_string()),
            source,
            project,
            space,
            chat,
            turn.profile.to_string(),
            capped(turn.began_ms),
            turn.end.to_string(),
            capped(usage.input),
            capped(usage.output),
            capped(usage.cache_read),
            capped(usage.cache_write),
            usage.cost_micros.map(capped),
            turn.by_itself,
            db::json(&turn.rests),
        ])?;
    }
    activity::keep(db, turn, &facts)
}

fn capped(count: u64) -> i64 {
    count.min(MOST_AT_ONCE) as i64
}

fn usage(row: &Row) -> rusqlite::Result<Usage> {
    Ok(Usage {
        input: count(row, 0)?,
        output: count(row, 1)?,
        cache_read: count(row, 2)?,
        cache_write: count(row, 3)?,
        cost_micros: row.get::<_, Option<i64>>(4)?.map(|it| it as u64),
    })
}

fn count(row: &Row, at: usize) -> rusqlite::Result<u64> {
    row.get::<_, i64>(at).map(|count| count as u64)
}

fn id<T: FromStr>(row: &Row, at: usize) -> Kept<T> {
    db::id(&row.get::<_, String>(at)?)
}

fn target(row: &Row, at: usize) -> Kept<ThreadTarget> {
    let its = target_columns::read(row, at)?;
    its.ok_or_else(|| StoreError::Unreadable("a turn without one project, space or chat".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use meh_link::api::usage::Ended;
    use meh_proto::{
        event::ModelChoice,
        id::{ProjectId, SpaceId, ThreadId},
        thread::TurnPause,
        usage_totals::UsageTotals,
    };
    use meh_testing::TestDir;

    struct Bench {
        _folder: TestDir,
        book: Book,
        its: (ThreadId, ProjectId, ProfileId),
    }

    impl Bench {
        fn new() -> Self {
            let folder = TestDir::new();
            let path = folder.join("gateway.db");
            drop(Store::open(&path).unwrap());
            let book = Book::open(&path).unwrap();
            let its = (
                ThreadId::made_at(1),
                ProjectId::made_at(1),
                ProfileId::made_at(1),
            );
            Self {
                _folder: folder,
                book,
                its,
            }
        }

        fn turn(&self, number: u64, ended_ms: u64, usage: impl Into<UsageTotals>) -> TurnUsed {
            TurnUsed {
                number,
                thread: self.its.0,
                parent: None,
                seq: number * 10,
                target: self.its.1.into(),
                profile: self.its.2,
                choice: ModelChoice {
                    model: "opus".into(),
                    effort: None,
                },
                began_ms: ended_ms - 1,
                ended_ms,
                end: Ended::Finished,
                usage: usage.into(),
                by_itself: false,
                rests: vec![],
                pull_request: None,
                did: None,
                made: None,
            }
        }

        fn in_a_space(&self, number: u64, space: SpaceId) -> TurnUsed {
            TurnUsed {
                thread: ThreadId::made_at(9),
                target: space.into(),
                ..self.turn(number, number, output(7))
            }
        }

        fn outputs(&self, starts: &[u64]) -> Vec<(u64, u64)> {
            let used = self.book.used(starts).unwrap().into_iter();
            used.map(|it| (it.since_ms, it.usage.output)).collect()
        }

        fn total_output(&self) -> u64 {
            let used = self.book.used(&[0]).unwrap();
            used.iter().map(|it| it.usage.output).sum()
        }

        fn replace(&self, old: DeviceId, new: DeviceId) {
            self.book
                .writes
                .with(|db| {
                    let tx = db.transaction()?;
                    self.book.replace_device(&tx, old, new)?;
                    tx.commit()?;
                    Ok::<(), StoreError>(())
                })
                .unwrap();
        }
    }

    fn output(output: u64) -> Usage {
        Usage {
            output,
            ..Usage::default()
        }
    }

    #[test]
    fn a_turn_in_a_space_counts_for_it() {
        let bench = Bench::new();
        let space = SpaceId::made_at(1);
        let turns = [bench.turn(1, 10, output(5)), bench.in_a_space(2, space)];
        bench.book.take(DeviceId::made_at(1), "a", &turns).unwrap();
        let used = bench.book.used(&[0]).unwrap().into_iter();
        let used: Vec<_> = used.map(|it| (it.target, it.usage.output)).collect();
        assert_eq!(used, [(bench.its.1.into(), 5), (space.into(), 7)]);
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

        for (worker, ledger) in [(one, "its database changed"), (other, "a")] {
            assert_eq!(bench.book.take(worker, ledger, &[]).unwrap(), 0);
            assert_eq!(bench.book.take(worker, ledger, &turns).unwrap(), 2);
            assert_eq!(bench.outputs(&[0]), [(0, 12)], "{ledger}");
        }
        assert_eq!(bench.book.devices().unwrap(), [one, other].into());
    }

    #[test]
    fn a_turn_sent_again_replaces_what_it_was() {
        let bench = Bench::new();
        let one = DeviceId::made_at(1);
        let by_model = |models: &[(&str, u64)]| {
            let by_model: BTreeMap<_, _> = models
                .iter()
                .map(|(model, used)| ((*model).to_owned(), output(*used)))
                .collect();
            UsageTotals {
                all: by_model.values().copied().sum(),
                by_model,
            }
        };
        let before = bench.turn(1, 10, by_model(&[("big", 50), ("small", 3)]));
        bench.book.take(one, "a", &[before]).unwrap();
        let after = bench.turn(1, 30, by_model(&[("big", 5)]));
        bench.book.take(one, "b", &[after]).unwrap();
        assert_eq!(bench.outputs(&[0, 20]), [(20, 5)]);
    }

    #[test]
    fn everything_a_thread_did_counts_where_it_is_now() {
        let bench = Bench::new();
        let [top, child, grandchild, other] = [1, 2, 3, 4].map(ThreadId::made_at);
        let turn = |number, thread, parent, used| TurnUsed {
            thread,
            parent,
            ..bench.turn(number, 10 * number, output(used))
        };
        let turns = [
            turn(1, top, None, 1),
            turn(2, child, Some(top), 2),
            turn(3, grandchild, Some(child), 4),
            turn(4, other, None, 8),
            turn(5, child, Some(other), 32),
            turn(6, top, None, 16),
        ];
        bench.book.take(DeviceId::made_at(1), "a", &turns).unwrap();
        let used = |all: Vec<Usage>| all.iter().map(|it| it.output).collect::<Vec<_>>();
        assert_eq!(used(bench.book.turns(top).unwrap()), [1, 16]);
        let of_both = [(child, output(34)), (grandchild, output(4))];
        let below = |thread, now: &[(ThreadId, Option<ThreadId>)]| {
            let below = bench.book.below(thread, &now.iter().copied().collect());
            bench.book.by_thread(&below.unwrap()).unwrap()
        };
        let adopted = [(child, Some(top)), (grandchild, Some(child))];
        let top_level = [(child, None), (grandchild, Some(child))];
        let child_is_deleted = [(top, None), (other, None), (grandchild, Some(child))];
        for (now, of_top, of_other) in [
            (&adopted[..], &of_both[..], &[][..]),
            (&top_level, &[], &[]),
            (&child_is_deleted, &[], &of_both),
            (&[], &[], &of_both),
        ] {
            assert_eq!(below(top, now), of_top, "{now:?}");
            assert_eq!(below(other, now), of_other, "{now:?}");
            assert_eq!(below(child, now), of_both[1..], "{now:?}");
        }
    }

    #[test]
    fn a_parent_that_cant_be_read_doesnt_hide_the_others() {
        let bench = Bench::new();
        let [top, child, odd] = [1, 2, 3].map(ThreadId::made_at);
        let turn = |number, thread| TurnUsed {
            thread,
            parent: Some(top),
            ..bench.turn(number, 10 * number, output(1))
        };
        let turns = [turn(1, child), turn(2, odd)];
        bench.book.take(DeviceId::made_at(1), "a", &turns).unwrap();
        bench.book.writes.with(|db| {
            let unread = "UPDATE used SET parent = CAST(x'ff' AS TEXT) WHERE thread = ?1";
            db.execute(unread, [odd.to_string()]).unwrap();
        });
        assert_eq!(bench.book.below(top, &Parents::new()).unwrap(), [child]);
    }

    #[test]
    fn a_turn_keeps_when_it_rested_once_for_all_its_models() {
        let bench = Bench::new();
        let rests = vec![TurnPause {
            from_ms: 3,
            to_ms: Some(5),
            for_you: true,
        }];
        let by_model = [("big", 5), ("small", 1)].map(|(name, used)| (name.into(), output(used)));
        let turn = TurnUsed {
            by_itself: true,
            rests: rests.clone(),
            ..bench.turn(
                1,
                10,
                UsageTotals {
                    all: output(6),
                    by_model: by_model.into(),
                },
            )
        };
        bench.book.take(DeviceId::made_at(1), "a", &[turn]).unwrap();
        let expected = Past {
            thread: bench.its.0,
            ended_ms: 10,
            turn: ActiveTurn {
                began_ms: 9,
                by_itself: true,
                rests,
            },
        };
        let kept = bench.book.past_turns(&[bench.its.0]).unwrap();
        assert_eq!(kept, [expected]);
    }

    #[test]
    fn a_long_question_doesnt_hold_up_what_comes_in() {
        let bench = Bench::new();
        let turns = [bench.turn(1, 10, output(5))];
        bench.book.reads.with(|db| {
            db.execute_batch("BEGIN; SELECT count(*) FROM used;")
                .unwrap();
            let had = bench.book.take(DeviceId::made_at(1), "a", &turns);
            assert_eq!(had.unwrap(), 1);
            db.execute_batch("COMMIT").unwrap();
        });
        assert_eq!(bench.outputs(&[0]), [(0, 5)]);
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
        let tally = UsageTotals {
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
        assert_eq!(used[0].priced_tokens, Some(10));
        let models: Vec<(String, String, i64)> = bench.book.reads.with(|db| {
            let mut query = db.prepare("SELECT model, chose, output FROM used").unwrap();
            let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
            rows.unwrap().map(std::result::Result::unwrap).collect()
        });
        let expected = [("big", 10), ("small", 2), ("", 3)];
        assert_eq!(
            models,
            expected.map(|(model, used)| (model.to_owned(), "opus".to_owned(), used)),
            "what it chose is never taken for what the agent said"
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
    fn priced_tokens_are_kept_alongside_cost_in_every_aggregate() {
        let bench = Bench::new();
        let priced = Usage {
            input: 10,
            output: 40,
            cost_micros: Some(500),
            ..Usage::default()
        };
        let turns = [bench.turn(1, 10, priced), bench.turn(2, 20, output(20))];
        bench.book.take(DeviceId::made_at(1), "a", &turns).unwrap();
        let used = bench.book.used(&[0]).unwrap();
        assert_eq!(
            (used[0].usage.total(), used[0].priced_tokens),
            (70, Some(50))
        );
        let turns = bench.book.turns_with_priced(bench.its.0).unwrap();
        let priced: Vec<_> = turns.iter().map(|(_, priced)| *priced).collect();
        assert_eq!(priced, [50, 0]);
        let by_thread = bench.book.by_thread_with_priced(&[bench.its.0]).unwrap();
        assert_eq!(by_thread[0].2, 50);
        let by_profile = bench.book.by_profile_with_priced(&[bench.its.0]).unwrap();
        assert_eq!(by_profile[&bench.its.2].1, 50);
        let without_pricing = bench.book.by_profile(&[bench.its.0]).unwrap();
        assert_eq!(without_pricing[&bench.its.2].total(), 70);
    }

    #[test]
    fn new_usage_bumps_the_books_version_but_a_replay_does_not() {
        let bench = Bench::new();
        let one = DeviceId::made_at(1);
        assert_eq!(bench.book.version(), 0);
        bench.book.take(one, "a", &[]).unwrap();
        assert_eq!(bench.book.version(), 0);
        bench
            .book
            .take(one, "a", &[bench.turn(1, 10, output(5))])
            .unwrap();
        assert_eq!(bench.book.version(), 1);
        bench
            .book
            .take(one, "a", &[bench.turn(1, 10, output(5))])
            .unwrap();
        assert_eq!(bench.book.version(), 1, "a replay changes nothing");
        bench
            .book
            .take(one, "a", &[bench.turn(2, 20, output(7))])
            .unwrap();
        assert_eq!(bench.book.version(), 2);
    }

    #[test]
    fn replacing_a_device_keeps_its_usage_and_cursor() {
        let bench = Bench::new();
        let (old, new) = (DeviceId::made_at(1), DeviceId::made_at(2));
        let turns = [bench.turn(1, 10, output(5)), bench.turn(2, 20, output(7))];
        bench.book.take(old, "a", &turns).unwrap();
        let before = bench.book.version();
        bench.replace(old, new);
        assert!(bench.book.version() > before);
        assert_eq!(bench.book.devices().unwrap(), [new].into());
        assert_eq!(bench.total_output(), 12);
        assert_eq!(bench.book.take(new, "a", &turns).unwrap(), 2);
        assert_eq!(
            bench.total_output(),
            12,
            "a replay after replacement adds none"
        );
        let third = bench.turn(3, 30, output(1));
        assert_eq!(bench.book.take(new, "a", &[third]).unwrap(), 3);
        assert_eq!(bench.total_output(), 13);
    }

    #[test]
    fn replacing_a_device_merges_a_ledger_the_new_one_already_has() {
        let (old, new) = (DeviceId::made_at(1), DeviceId::made_at(2));
        for (old_number, new_number) in [(2, 5), (5, 2)] {
            let bench = Bench::new();
            let old_turn = TurnUsed {
                thread: ThreadId::made_at(2),
                ..bench.turn(old_number, 10, output(5))
            };
            let new_turn = bench.turn(new_number, 20, output(7));
            bench
                .book
                .take(new, "a", std::slice::from_ref(&new_turn))
                .unwrap();
            bench
                .book
                .take(old, "a", std::slice::from_ref(&old_turn))
                .unwrap();
            let before = bench.total_output();
            assert_eq!(before, 12);
            bench.replace(old, new);
            assert_eq!(bench.book.devices().unwrap(), [new].into());
            assert_eq!(bench.total_output(), 12, "both rows survive the merge");
            let had = old_number.max(new_number);
            assert_eq!(bench.book.take(new, "a", &[old_turn]).unwrap(), had);
            assert_eq!(bench.total_output(), 12, "the merged cursor stops a replay");
            assert_eq!(bench.book.take(new, "a", &[new_turn]).unwrap(), had);
            assert_eq!(bench.total_output(), 12);
        }
    }

    #[test]
    fn replacing_a_device_twice_or_again_is_idempotent() {
        let bench = Bench::new();
        let (old, new, third) = (
            DeviceId::made_at(1),
            DeviceId::made_at(2),
            DeviceId::made_at(3),
        );
        let turns = [bench.turn(1, 10, output(5))];
        bench.book.take(old, "a", &turns).unwrap();
        bench.replace(old, new);
        bench.replace(old, new);
        assert_eq!(bench.book.devices().unwrap(), [new].into());
        assert_eq!(bench.total_output(), 5);
        bench.replace(new, third);
        assert_eq!(bench.book.devices().unwrap(), [third].into());
        assert_eq!(bench.total_output(), 5);
    }

    #[test]
    fn readings_are_kept_a_while_and_not_all_of_them() {
        let bench = Bench::new();
        let profile = ProfileId::made_at(1);
        let reading = |as_of_ms, window: &str| Reading {
            name: None,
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

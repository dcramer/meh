use super::{Result, Store, json, parse};
use meh_link::{
    api::ask,
    load::{DAY_MS, Load, Moment, day_until, moment_of},
};
use meh_proto::id::{DeviceId, ThreadId};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeMap;

pub(super) const TABLES: &str = "CREATE TABLE measured (
         worker TEXT PRIMARY KEY,
         load TEXT NOT NULL,
         memory TEXT NOT NULL,
         disk TEXT NOT NULL
     ) STRICT, WITHOUT ROWID;
     CREATE TABLE moments (
         worker TEXT NOT NULL,
         at_ms INTEGER NOT NULL,
         cpu_percent INTEGER NOT NULL,
         memory_bytes INTEGER NOT NULL,
         threads_bytes INTEGER NOT NULL,
         PRIMARY KEY (worker, at_ms)
     ) STRICT, WITHOUT ROWID;";

#[derive(Debug, PartialEq)]
pub struct Measured {
    pub load: Load,
    pub memory: BTreeMap<ThreadId, u64>,
    pub disk: BTreeMap<ThreadId, u64>,
}

impl Store {
    pub fn put_measured(&self, worker: DeviceId, its: &ask::Measured, now_ms: u64) -> Result<()> {
        let id = worker.to_string();
        let day = day_until(now_ms);
        let kept = *day.start()..=day.end().saturating_add(DAY_MS);
        let is_kept = |it: &&Moment| kept.contains(&it.at_ms) && moment_of(it.at_ms) == it.at_ms;
        self.fast.all_or_nothing(|db| {
            let disk = its.disk.as_ref().map(json);
            db.execute(
                "INSERT INTO measured (worker, load, memory, disk)
                 VALUES (?1, ?2, ?3, coalesce(?4, '{}'))
                 ON CONFLICT (worker) DO UPDATE SET
                     load = excluded.load, memory = excluded.memory, disk = coalesce(?4, disk)",
                params![id, json(&its.load), json(&its.memory), disk],
            )?;
            for moment in its.moments.iter().filter(is_kept) {
                db.execute(
                    "INSERT INTO moments (worker, at_ms, cpu_percent, memory_bytes, threads_bytes)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT (worker, at_ms) DO UPDATE SET
                         cpu_percent = excluded.cpu_percent,
                         threads_bytes = iif(excluded.memory_bytes >= memory_bytes,
                             excluded.threads_bytes, threads_bytes),
                         memory_bytes = max(excluded.memory_bytes, memory_bytes)",
                    params![
                        id,
                        whole(moment.at_ms),
                        moment.cpu_percent,
                        whole(moment.memory_bytes),
                        whole(moment.threads_bytes),
                    ],
                )?;
            }
            db.execute(
                "DELETE FROM moments WHERE worker = ?1 AND NOT at_ms BETWEEN ?2 AND ?3",
                params![id, whole(*kept.start()), whole(*kept.end())],
            )?;
            Ok(())
        })?;
        Ok(())
    }

    pub fn measured(&self, worker: DeviceId) -> Result<Option<Measured>> {
        let mut query = self
            .fast
            .prepare("SELECT load, memory, disk FROM measured WHERE worker = ?1")?;
        let columns = |row: &rusqlite::Row| -> rusqlite::Result<[String; 3]> {
            Ok([row.get(0)?, row.get(1)?, row.get(2)?])
        };
        let found = query.query_row([worker.to_string()], columns).optional()?;
        let Some([load, memory, disk]) = found else {
            return Ok(None);
        };
        Ok(Some(Measured {
            load: parse(&load)?,
            memory: parse(&memory)?,
            disk: parse(&disk)?,
        }))
    }

    pub fn moments(&self, worker: DeviceId, now_ms: u64) -> Result<Vec<Moment>> {
        let mut query = self.fast.prepare(
            "SELECT at_ms, cpu_percent, memory_bytes, threads_bytes FROM moments
             WHERE worker = ?1 AND at_ms >= ?2 ORDER BY at_ms",
        )?;
        let since = whole(*day_until(now_ms).start());
        let rows = query.query_map(params![worker.to_string(), since], |row| {
            Ok(Moment {
                at_ms: row.get::<_, i64>(0)? as u64,
                cpu_percent: row.get(1)?,
                memory_bytes: row.get::<_, i64>(2)? as u64,
                threads_bytes: row.get::<_, i64>(3)? as u64,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

pub(super) fn forget(db: &Connection, worker: &str) -> rusqlite::Result<()> {
    db.execute("DELETE FROM measured WHERE worker = ?1", [worker])?;
    db.execute("DELETE FROM moments WHERE worker = ?1", [worker])?;
    Ok(())
}

fn whole(count: u64) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::super::{Gone, STEPS, open};
    use super::*;
    use crate::migrate::migrate;
    use meh_link::{
        api::WorkerInfo,
        load::{MOMENT_MS, MOMENTS},
    };
    use std::path::PathBuf;

    const NOW: u64 = 1_797_300_000_000 / MOMENT_MS * MOMENT_MS;

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let name = format!("meh-measured-{:x}", rand::random::<u64>());
            let folder = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        fn path(&self) -> PathBuf {
            self.0.join("gateway.db")
        }

        fn store(&self) -> Store {
            Store::open(&self.path()).unwrap()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn moment(at_ms: u64, cpu_percent: u8, memory_bytes: u64, threads_bytes: u64) -> Moment {
        Moment {
            at_ms,
            cpu_percent,
            memory_bytes,
            threads_bytes,
        }
    }

    fn with(moments: Vec<Moment>) -> ask::Measured {
        ask::Measured {
            load: Load {
                cores: 8,
                ..Load::default()
            },
            moments,
            memory: BTreeMap::new(),
            disk: None,
        }
    }

    #[test]
    fn a_moment_thats_sent_again_counts_once_and_keeps_the_most_memory() {
        let folder = Folder::new();
        let (store, worker) = (folder.store(), DeviceId::made_at(1));
        let put = |its| store.put_measured(worker, &with(vec![its]), NOW).unwrap();
        put(moment(NOW, 10, 80, 60));
        put(moment(NOW, 10, 80, 60));
        put(moment(NOW, 30, 50, 50));
        let kept = |worker| store.moments(worker, NOW).unwrap();
        assert_eq!(kept(worker), [moment(NOW, 30, 80, 60)]);
        put(moment(NOW, 20, 90, 10));
        assert_eq!(kept(worker), [moment(NOW, 20, 90, 10)]);
        assert_eq!(kept(DeviceId::made_at(2)), []);
    }

    #[test]
    fn only_a_day_is_kept_whatever_a_device_sends() {
        let folder = Folder::new();
        let (store, worker) = (folder.store(), DeviceId::made_at(1));
        let all = (0..500).map(|back| moment(NOW - back * MOMENT_MS, 1, 1, 1));
        let odd = [NOW + 1, NOW + 2 * DAY_MS, u64::MAX].map(|at| moment(at, 1, 1, 1));
        let sent = with(all.chain(odd).collect());
        store.put_measured(worker, &sent, NOW).unwrap();
        let kept = store.moments(worker, NOW).unwrap();
        assert_eq!(kept.len(), MOMENTS);
        assert_eq!(kept.last().unwrap().at_ms, NOW);

        let later = NOW + 10 * MOMENT_MS;
        assert_eq!(store.moments(worker, later).unwrap().len(), MOMENTS - 10);
        store.put_measured(worker, &with(vec![]), later).unwrap();
        let rows = "SELECT count(*) FROM moments";
        let rows: i64 = store.fast.0.query_row(rows, [], |row| row.get(0)).unwrap();
        assert_eq!(rows as usize, MOMENTS - 10);
    }

    #[test]
    fn folders_stay_as_they_were_until_theyre_measured_again() {
        let folder = Folder::new();
        let (store, worker) = (folder.store(), DeviceId::made_at(1));
        let (one, other) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let put = |memory: u64, disk: Option<u64>| {
            let its = ask::Measured {
                memory: [(one, memory)].into(),
                disk: disk.map(|bytes| [(other, bytes)].into()),
                ..with(vec![])
            };
            store.put_measured(worker, &its, NOW).unwrap();
            let kept = store.measured(worker).unwrap().unwrap();
            (kept.memory[&one], kept.disk.get(&other).copied())
        };
        assert_eq!(put(1, None), (1, None));
        assert_eq!(put(2, Some(7)), (2, Some(7)));
        assert_eq!(put(3, None), (3, Some(7)));
        assert_eq!(put(3, Some(5)), (3, Some(5)));
    }

    #[test]
    fn an_older_gateway_keeps_its_devices_and_learns_how_busy_they_are_until_theyre_gone() {
        let folder = Folder::new();
        let (worker, info) = (DeviceId::made_at(1), WorkerInfo::default());
        let mut old = open(&folder.path(), "FULL").unwrap();
        migrate(&mut old, None, &STEPS[..9]).unwrap();
        let its = params![worker.to_string(), json(&info)];
        old.execute("INSERT INTO workers VALUES (?1, ?2)", its)
            .unwrap();
        drop(old);

        let store = folder.store();
        assert_eq!(store.workers().unwrap(), [(worker, info)].into());
        assert_eq!(store.measured(worker).unwrap(), None);
        let sent = with(vec![moment(NOW, 1, 1, 1)]);
        store.put_measured(worker, &sent, NOW).unwrap();
        drop(store);

        let store = folder.store();
        assert_eq!(store.measured(worker).unwrap().unwrap().load, sent.load);
        let gone = Gone {
            devices: vec![worker],
            ..Gone::default()
        };
        store.put_changes(&[], &gone).unwrap();
        assert_eq!(store.measured(worker).unwrap(), None);
        assert_eq!(store.moments(worker, NOW).unwrap(), []);
    }
}

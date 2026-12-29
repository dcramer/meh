use crate::{
    GatewayError, Result, Step, View,
    base::db::{Stored, json, parse, those_read},
};
use meh_link::{
    api::worker_rpc,
    pairing::DeviceKind,
    storage_usage::{CleanUp, HostStorage, ThreadStorage, drop_the_smallest_records},
    system_load::{DAY_MS, LoadReport, LoadSample, SystemLoad, ThreadLoad, day_until, moment_of},
};
use meh_proto::id::{DeviceId, ThreadId};
use meh_thread::when_it_goes;
use rusqlite::{Connection, params};
use std::collections::{BTreeMap, BTreeSet};

pub const TABLES: &str = "CREATE TABLE measured (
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

pub const CLEAN_UPS: &str = "UPDATE measured SET disk = '{}';
     ALTER TABLE measured ADD COLUMN cleaned TEXT NOT NULL DEFAULT '[]';";

pub const CPU_AND_OWN: &str = "ALTER TABLE measured ADD COLUMN cpu TEXT;
     ALTER TABLE measured ADD COLUMN own TEXT;
     ALTER TABLE moments ADD COLUMN threads_cpu_percent INTEGER;";

const MOST_WITH_JUST_A_RECORD: usize = 20;

struct Measured {
    load: SystemLoad,
    memory: BTreeMap<ThreadId, u64>,
    cpu: Option<BTreeMap<ThreadId, u8>>,
    taken: BTreeMap<ThreadId, ThreadStorage>,
    own: Option<HostStorage>,
    cleaned: Vec<CleanUp>,
}

pub fn takes(step: &mut Step, worker: DeviceId, its: &worker_rpc::Measured) -> Result<()> {
    let device = step.settings().devices.get(&worker);
    if device.is_none_or(|device| device.kind != DeviceKind::Computer) {
        return Err(GatewayError::NotPaired);
    }
    Ok(put(step.tx(), worker, its, step.now_ms())?)
}

pub fn forget(step: &mut Step, worker: DeviceId) -> Result<()> {
    Ok(drop_all(step.tx(), worker)?)
}

pub fn load_of(view: &View, worker: DeviceId, now_ms: u64) -> Result<LoadReport> {
    let Some(mut measured) = view.read(|db| measured(db, worker))? else {
        return Ok(LoadReport::default());
    };
    let runs_there = |thread: &ThreadId| {
        let listed = view.index().threads.get(thread);
        listed.is_some_and(|listed| listed.worker == worker)
    };
    measured.taken.retain(|thread, _| runs_there(thread));
    drop_the_smallest_records(&mut measured.taken, MOST_WITH_JUST_A_RECORD);
    let (memory, taken) = (&measured.memory, &measured.taken);
    let cpu = measured.cpu.as_ref();
    let threads: BTreeSet<ThreadId> = memory.keys().chain(taken.keys()).copied().collect();
    let stays_ms = view.index().state.advanced.finished_stays_ms();
    let goes_at_ms = |thread: &ThreadId, taken: &ThreadStorage| {
        let listed = view.index().threads.get(thread)?;
        let is_archived = listed.summary.archived.is_some();
        let is_used = memory.get(thread).is_some_and(|bytes| *bytes > 0);
        if taken.goes_bytes() == 0 || (is_used && !is_archived) {
            return None;
        }
        when_it_goes(&listed.summary, taken.worked_in_ms, stays_ms).at_ms
    };
    let threads = threads.into_iter().filter(runs_there);
    let threads = threads.map(|thread| {
        let taken = taken.get(&thread).cloned().unwrap_or_default();
        ThreadLoad {
            thread,
            cpu_percent: cpu.map(|cpu| cpu.get(&thread).copied().unwrap_or(0)),
            memory_bytes: memory.get(&thread).copied().unwrap_or(0),
            goes_at_ms: goes_at_ms(&thread, &taken),
            taken,
        }
    });
    let mut cleaned = measured.cleaned;
    cleaned.retain(|it| runs_there(&it.thread));
    let threads: Vec<_> = threads.collect();
    let named = threads.iter().map(|its| its.thread);
    let named = named.chain(cleaned.iter().map(|its| its.thread));
    Ok(LoadReport {
        not_on_the_list: view.not_on_the_list(named),
        threads,
        moments: view.read(|db| moments(db, worker, now_ms))?,
        load: measured.load,
        own: measured.own,
        cleaned,
    })
}

pub fn sizes_on(view: &View, worker: DeviceId) -> Result<BTreeMap<ThreadId, ThreadStorage>> {
    let its = "SELECT disk FROM measured WHERE worker = ?1";
    let read = |(taken,): (String,)| parse(&taken);
    let its = view.read(|db| those_read(db, "measured", its, [worker.to_string()], read))?;
    let its: Vec<BTreeMap<ThreadId, ThreadStorage>> = its;
    Ok(its.into_iter().next().unwrap_or_default())
}

fn put(db: &Connection, worker: DeviceId, its: &worker_rpc::Measured, now_ms: u64) -> Stored<()> {
    let id = worker.to_string();
    let day = day_until(now_ms);
    let kept = *day.start()..=day.end().saturating_add(DAY_MS);
    let is_kept = |it: &&LoadSample| kept.contains(&it.at_ms) && moment_of(it.at_ms) == it.at_ms;
    let taken = its.taken.as_ref().map(json);
    let cleaned = its.cleaned.as_ref().map(json);
    let (cpu, own) = (its.cpu.as_ref().map(json), its.own.as_ref().map(json));
    db.execute(
        "INSERT INTO measured (worker, load, memory, disk, cleaned, cpu, own)
         VALUES (?1, ?2, ?3, coalesce(?4, '{}'), coalesce(?5, '[]'), ?6, ?7)
         ON CONFLICT (worker) DO UPDATE SET
             load = excluded.load, memory = excluded.memory, disk = coalesce(?4, disk),
             cleaned = coalesce(?5, cleaned), cpu = excluded.cpu, own = coalesce(?7, own)",
        params![
            id,
            json(&its.load),
            json(&its.memory),
            taken,
            cleaned,
            cpu,
            own
        ],
    )?;
    for moment in its.moments.iter().filter(is_kept) {
        db.execute(
            "INSERT INTO moments
                 (worker, at_ms, cpu_percent, memory_bytes, threads_bytes, threads_cpu_percent)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (worker, at_ms) DO UPDATE SET
                 cpu_percent = excluded.cpu_percent,
                 threads_cpu_percent = excluded.threads_cpu_percent,
                 threads_bytes = iif(excluded.memory_bytes >= memory_bytes,
                     excluded.threads_bytes, threads_bytes),
                 memory_bytes = max(excluded.memory_bytes, memory_bytes)",
            params![
                id,
                whole(moment.at_ms),
                moment.cpu_percent,
                whole(moment.memory_bytes),
                whole(moment.threads_bytes),
                moment.threads_cpu_percent,
            ],
        )?;
    }
    db.execute(
        "DELETE FROM moments WHERE worker = ?1 AND NOT at_ms BETWEEN ?2 AND ?3",
        params![id, whole(*kept.start()), whole(*kept.end())],
    )?;
    Ok(())
}

fn measured(db: &Connection, worker: DeviceId) -> Stored<Option<Measured>> {
    let its = "SELECT load, memory, disk, cleaned, cpu, own FROM measured WHERE worker = ?1";
    type Row = (
        String,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
    );
    let read = |(load, memory, taken, cleaned, cpu, own): Row| {
        Ok(Measured {
            cpu: cpu.map(|cpu| parse(&cpu)).transpose()?,
            own: own.map(|own| parse(&own)).transpose()?,
            load: parse(&load)?,
            memory: parse(&memory)?,
            taken: parse(&taken)?,
            cleaned: parse(&cleaned)?,
        })
    };
    let found: Vec<_> = those_read(db, "measured", its, [worker.to_string()], read)?;
    Ok(found.into_iter().next())
}

fn moments(db: &Connection, worker: DeviceId, now_ms: u64) -> Stored<Vec<LoadSample>> {
    let mut query = db.prepare(
        "SELECT at_ms, cpu_percent, memory_bytes, threads_bytes, threads_cpu_percent FROM moments
         WHERE worker = ?1 AND at_ms >= ?2 ORDER BY at_ms",
    )?;
    let since = whole(*day_until(now_ms).start());
    let rows = query.query_map(params![worker.to_string(), since], |row| {
        Ok(LoadSample {
            at_ms: row.get::<_, i64>(0)? as u64,
            cpu_percent: row.get(1)?,
            memory_bytes: row.get::<_, i64>(2)? as u64,
            threads_bytes: row.get::<_, i64>(3)? as u64,
            threads_cpu_percent: row.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn drop_all(db: &Connection, worker: DeviceId) -> Stored<()> {
    let id = worker.to_string();
    db.execute("DELETE FROM measured WHERE worker = ?1", [&id])?;
    db.execute("DELETE FROM moments WHERE worker = ?1", [&id])?;
    Ok(())
}

fn whole(count: u64) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests;

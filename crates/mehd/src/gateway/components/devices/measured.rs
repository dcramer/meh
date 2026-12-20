use crate::gateway::{
    GatewayError, Result, Step, View,
    base::db::{Stored, json, parse},
};
use meh_link::{
    api::ask,
    disk::{CleanUp, Taken},
    load::{DAY_MS, Load, LoadReport, Moment, ThreadLoad, day_until, moment_of},
    pairing::DeviceKind,
};
use meh_proto::id::{DeviceId, ThreadId};
use meh_thread::worktree_goes_at_ms;
use rusqlite::{Connection, OptionalExtension, params};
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

struct Measured {
    load: Load,
    memory: BTreeMap<ThreadId, u64>,
    taken: BTreeMap<ThreadId, Taken>,
    cleaned: Vec<CleanUp>,
}

pub fn takes(step: &mut Step, worker: DeviceId, its: &ask::Measured) -> Result<()> {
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
    let Some(measured) = view.read(|db| measured(db, worker))? else {
        return Ok(LoadReport::default());
    };
    let (memory, taken) = (&measured.memory, &measured.taken);
    let threads: BTreeSet<ThreadId> = memory.keys().chain(taken.keys()).copied().collect();
    let stays_ms = view.index().state.advanced.finished_stays_ms();
    let goes_at_ms = |thread: &ThreadId, taken: &Taken| {
        let listed = view.index().threads.get(thread)?;
        let is_archived = listed.summary.archived.is_some();
        let is_chat = view.index().state.is_for_chats(listed.project);
        let is_used = is_chat || memory.get(thread).is_some_and(|bytes| *bytes > 0);
        if taken.goes_bytes() == 0 || (is_used && !is_archived) {
            return None;
        }
        let unsaved = listed.there.unsaved.is_some();
        let goes_at_ms = worktree_goes_at_ms(&listed.summary, unsaved, stays_ms)?;
        let worked_in_ms = taken.worked_in_ms.filter(|_| !is_archived);
        let until_unused_ms = worked_in_ms.zip(stays_ms).map(|(at, stays)| at + stays);
        Some(goes_at_ms.max(until_unused_ms.unwrap_or(0)))
    };
    let runs_there = |thread: &ThreadId| {
        let listed = view.index().threads.get(thread);
        listed.is_some_and(|listed| listed.worker == worker)
    };
    let threads = threads.into_iter().filter(runs_there);
    let threads = threads.map(|thread| {
        let taken = taken.get(&thread).cloned().unwrap_or_default();
        ThreadLoad {
            thread,
            memory_bytes: memory.get(&thread).copied().unwrap_or(0),
            disk_bytes: taken.all_bytes(),
            goes_at_ms: goes_at_ms(&thread, &taken),
            taken,
        }
    });
    let mut cleaned = measured.cleaned;
    cleaned.retain(|it| runs_there(&it.thread));
    Ok(LoadReport {
        threads: threads.collect(),
        moments: view.read(|db| moments(db, worker, now_ms))?,
        load: measured.load,
        cleaned,
    })
}

fn put(db: &Connection, worker: DeviceId, its: &ask::Measured, now_ms: u64) -> Stored<()> {
    let id = worker.to_string();
    let day = day_until(now_ms);
    let kept = *day.start()..=day.end().saturating_add(DAY_MS);
    let is_kept = |it: &&Moment| kept.contains(&it.at_ms) && moment_of(it.at_ms) == it.at_ms;
    let taken = its.taken.as_ref().map(json);
    let cleaned = its.cleaned.as_ref().map(json);
    db.execute(
        "INSERT INTO measured (worker, load, memory, disk, cleaned)
         VALUES (?1, ?2, ?3, coalesce(?4, '{}'), coalesce(?5, '[]'))
         ON CONFLICT (worker) DO UPDATE SET
             load = excluded.load, memory = excluded.memory, disk = coalesce(?4, disk),
             cleaned = coalesce(?5, cleaned)",
        params![id, json(&its.load), json(&its.memory), taken, cleaned],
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
}

fn measured(db: &Connection, worker: DeviceId) -> Stored<Option<Measured>> {
    let mut query =
        db.prepare("SELECT load, memory, disk, cleaned FROM measured WHERE worker = ?1")?;
    let columns = |row: &rusqlite::Row| <(String, String, String, String)>::try_from(row);
    let found = query.query_row([worker.to_string()], columns).optional()?;
    let Some((load, memory, taken, cleaned)) = found else {
        return Ok(None);
    };
    Ok(Some(Measured {
        load: parse(&load)?,
        memory: parse(&memory)?,
        taken: parse(&taken)?,
        cleaned: parse(&cleaned)?,
    }))
}

fn moments(db: &Connection, worker: DeviceId, now_ms: u64) -> Stored<Vec<Moment>> {
    let mut query = db.prepare(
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

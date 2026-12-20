use crate::gateway::base::{
    Tx,
    db::{Stored, json, pair, those_read},
};
use meh_link::api::{AppInfo, WorkerInfo};
use meh_proto::id::DeviceId;
use std::collections::BTreeMap;

pub fn workers(tx: &Tx) -> Stored<BTreeMap<DeviceId, WorkerInfo>> {
    let all = "SELECT id, info FROM workers";
    those_read(tx, "workers", all, [], pair)
}

pub(super) fn has_worker(tx: &Tx, worker: DeviceId) -> Stored<bool> {
    let is_there = "SELECT EXISTS (SELECT 1 FROM workers WHERE id = ?1)";
    Ok(tx.query_row(is_there, [worker.to_string()], |row| row.get(0))?)
}

pub fn apps(tx: &Tx) -> Stored<BTreeMap<DeviceId, AppInfo>> {
    let all = "SELECT id, info FROM apps";
    those_read(tx, "apps", all, [], pair)
}

pub(super) fn put_worker(tx: &Tx, worker: DeviceId, info: &WorkerInfo) -> Stored<()> {
    let put = "INSERT INTO workers (id, info) VALUES (?1, ?2)
               ON CONFLICT (id) DO UPDATE SET info = excluded.info";
    tx.execute(put, [worker.to_string(), json(info)])?;
    Ok(())
}

pub(super) fn put_app(tx: &Tx, app: DeviceId, info: &AppInfo) -> Stored<()> {
    let put = "INSERT INTO apps (id, info) VALUES (?1, ?2)
               ON CONFLICT (id) DO UPDATE SET info = excluded.info";
    tx.execute(put, [app.to_string(), json(info)])?;
    Ok(())
}

pub(super) fn forget(tx: &Tx, device: DeviceId) -> Stored<()> {
    let device = device.to_string();
    tx.execute("DELETE FROM workers WHERE id = ?1", [&device])?;
    tx.execute("DELETE FROM apps WHERE id = ?1", [&device])?;
    Ok(())
}

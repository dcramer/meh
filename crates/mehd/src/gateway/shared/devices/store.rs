use crate::gateway::base::{
    Tx,
    db::{Stored, id, json, parse},
};
use meh_link::api::{AppInfo, WorkerInfo};
use meh_proto::id::DeviceId;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;

fn rows<T: DeserializeOwned>(tx: &Tx, all: &str) -> Stored<BTreeMap<DeviceId, T>> {
    let mut all = tx.prepare(all)?;
    let all = all.query_map([], |row| <(String, String)>::try_from(row))?;
    all.map(|row| {
        let (device, info) = row?;
        Ok((id(&device)?, parse(&info)?))
    })
    .collect()
}

pub fn workers(tx: &Tx) -> Stored<BTreeMap<DeviceId, WorkerInfo>> {
    rows(tx, "SELECT id, info FROM workers")
}

pub fn apps(tx: &Tx) -> Stored<BTreeMap<DeviceId, AppInfo>> {
    rows(tx, "SELECT id, info FROM apps")
}

pub(super) fn put_worker(tx: &Tx, worker: DeviceId, info: &WorkerInfo) -> Stored<()> {
    let put = "INSERT OR REPLACE INTO workers (id, info) VALUES (?1, ?2)";
    tx.execute(put, [worker.to_string(), json(info)])?;
    Ok(())
}

pub(super) fn put_app(tx: &Tx, app: DeviceId, info: &AppInfo) -> Stored<()> {
    let put = "INSERT OR REPLACE INTO apps (id, info) VALUES (?1, ?2)";
    tx.execute(put, [app.to_string(), json(info)])?;
    Ok(())
}

pub(super) fn forget(tx: &Tx, device: DeviceId) -> Stored<()> {
    let device = device.to_string();
    tx.execute("DELETE FROM workers WHERE id = ?1", [&device])?;
    tx.execute("DELETE FROM apps WHERE id = ?1", [&device])?;
    Ok(())
}

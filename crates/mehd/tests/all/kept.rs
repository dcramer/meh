use meh_link::{
    pairing::{Bytes, Introduction},
    shared::{Connector, Device, Project},
};
use meh_proto::id::{ConnectorId, DeviceId, ProjectId};
use rusqlite::{Connection, OpenFlags, params};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const OLD: &str = include_str!("../../src/gateway/store/from_changes/old.sql");

pub fn secrets(gateway: &Path) -> BTreeMap<String, String> {
    let only_reads = OpenFlags::SQLITE_OPEN_READ_ONLY;
    let Ok(db) = Connection::open_with_flags(gateway.join("gateway.db"), only_reads) else {
        return BTreeMap::new();
    };
    let Ok(mut all) = db.prepare("SELECT name, value FROM secrets") else {
        return BTreeMap::new();
    };
    let all = all.query_map([], |row| row.try_into()).unwrap();
    all.map(Result::unwrap).collect()
}

pub fn receipt_key(gateway: &Path) -> String {
    let db = Connection::open(gateway.join("gateway.db")).unwrap();
    let key = "SELECT held FROM kept WHERE kind = 'receipt-key'";
    let key: String = db.query_row(key, [], |row| row.get(0)).unwrap();
    serde_json::from_str(&key).unwrap()
}

pub fn keeps(gateway: &Path, secret: &str) -> bool {
    secrets(gateway).values().any(|it| it.contains(secret))
}

pub fn files_with(folder: &Path, secret: &str) -> Vec<PathBuf> {
    let mut found = vec![];
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|it| it.is_dir()) {
            found.extend(files_with(&path, secret));
        } else if let Ok(bytes) = std::fs::read(&path)
            && bytes
                .windows(secret.len())
                .any(|it| it == secret.as_bytes())
        {
            found.push(path);
        }
    }
    found
}

fn rows<I: DeserializeOwned, T: DeserializeOwned>(db: &Connection, kind: &str) -> Vec<(I, T)> {
    let all = "SELECT id, json FROM settings WHERE kind = ?1";
    let mut all = db.prepare(all).unwrap();
    let row = |row: &rusqlite::Row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?));
    let all = all.query_map([kind], row).unwrap().map(Result::unwrap);
    let read = |(id, json): (String, String)| {
        let id = serde_json::from_value(id.into()).unwrap();
        (id, serde_json::from_str(&json).unwrap())
    };
    all.map(read).collect()
}

fn put(db: &Connection, slot: &str, mut change: Value) {
    change["stamp"] = json!({"ms": 1, "count": 0, "device": DeviceId::made_at(1)});
    db.execute(
        "INSERT INTO changes (slot, change, signature) VALUES (?1, ?2, x'')",
        params![slot, change.to_string()],
    )
    .unwrap();
}

fn put_device(db: &Connection, device: &Introduction) {
    let change = json!({"set": "device", "device": device});
    put(db, &format!("device/{}", device.id), change);
}

pub fn older(from: &Path, to: &Path) {
    let now = Connection::open(from.join("gateway.db")).unwrap();
    let place = to.join("gateway.db");
    let _ = std::fs::remove_file(&place);
    let db = Connection::open(place).unwrap();
    db.execute_batch(OLD).unwrap();
    db.execute("DELETE FROM changes", []).unwrap();
    let install: String = now
        .query_row("SELECT id FROM install", [], |row| row.get(0))
        .unwrap();
    db.execute("UPDATE install SET id = ?1", [install]).unwrap();
    for (id, device) in rows::<DeviceId, Device>(&now, "device") {
        let Device {
            name,
            kind,
            key,
            gateway,
            ..
        } = device;
        let device = Introduction {
            id,
            key,
            name,
            kind,
        };
        put_device(&db, &device);
        let (addresses, certificate) = match gateway {
            Some(gateway) => (gateway.addresses, gateway.certificate),
            None => (vec![], Bytes(vec![])),
        };
        let change = json!({
            "set": "gateway", "id": id, "addresses": addresses, "certificate": certificate,
        });
        put(&db, &format!("device/{id}/gateway"), change);
    }
    for (id, project) in rows::<ProjectId, Project>(&now, "project") {
        let change = json!({"set": "project", "id": id, "name": project.name});
        put(&db, &format!("project/{id}"), change);
    }
    for (id, connector) in rows::<ConnectorId, Connector>(&now, "connector") {
        let Connector { name, server, .. } = connector;
        let change = json!({"set": "connector", "id": id, "name": name, "server": server});
        put(&db, &format!("connector/{id}"), change);
    }
    let secrets = serde_json::to_string(&secrets(from)).unwrap();
    std::fs::write(to.join("secrets.json"), secrets).unwrap();
}

pub fn knows(gateway: &Path, device: Introduction) {
    let db = Connection::open(gateway.join("gateway.db")).unwrap();
    let older = "SELECT count(*) FROM sqlite_schema WHERE name = 'changes'";
    let is_older: i64 = db.query_row(older, [], |row| row.get(0)).unwrap();
    if is_older > 0 {
        return put_device(&db, &device);
    }
    let its = Device {
        name: device.name,
        kind: device.kind,
        key: device.key,
        gateway: None,
        tags: Default::default(),
        group: None,
        no_threads: false,
        most_turns: None,
        habitat: None,
        concerns: Default::default(),
        suspended: None,
        may: None,
    };
    let row = params![device.id.to_string(), serde_json::to_string(&its).unwrap()];
    db.execute("INSERT INTO settings VALUES ('device', ?1, ?2)", row)
        .unwrap();
}

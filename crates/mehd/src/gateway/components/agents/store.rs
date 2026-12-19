use super::{Said, SaidBy};
use crate::gateway::base::{
    Tx,
    db::{Stored, id, json, parse},
};
use meh_link::api::agents::ModelsSaid;
use meh_proto::id::{DeviceId, ProfileId};
use rusqlite::params;
use std::collections::BTreeMap;

pub const MODELS: &str = "CREATE TABLE models (
         worker TEXT NOT NULL,
         profile TEXT NOT NULL,
         agent TEXT NOT NULL,
         as_of_ms INTEGER NOT NULL,
         models TEXT NOT NULL,
         PRIMARY KEY (worker, profile)
     ) STRICT, WITHOUT ROWID;";

type Row = (String, String, String, i64, String);

pub(super) fn models(tx: &Tx) -> Stored<BTreeMap<ProfileId, SaidBy>> {
    let mut query = tx.prepare("SELECT worker, profile, agent, as_of_ms, models FROM models")?;
    let mut all: BTreeMap<_, SaidBy> = BTreeMap::new();
    for row in query.query_map([], |row| Row::try_from(row))? {
        match read(row?) {
            Ok((device, profile, said)) => {
                all.entry(profile).or_default().insert(device, said);
            }
            Err(error) => meh_telemetry::report!(error, "couldn't read a device's models"),
        }
    }
    Ok(all)
}

fn read((device, profile, agent, as_of_ms, models): Row) -> Stored<(DeviceId, ProfileId, Said)> {
    let is = ModelsSaid {
        agent,
        models: parse(&models)?,
    };
    let as_of_ms = as_of_ms.max(0) as u64;
    Ok((id(&device)?, id(&profile)?, Said { is, as_of_ms }))
}

pub(super) fn put_models(
    tx: &Tx,
    device: DeviceId,
    profile: ProfileId,
    said: Option<&Said>,
) -> Stored<()> {
    let (device, profile) = (device.to_string(), profile.to_string());
    match said {
        Some(Said { is, as_of_ms }) => tx.execute(
            "INSERT OR REPLACE INTO models (worker, profile, agent, as_of_ms, models)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                device,
                profile,
                is.agent,
                *as_of_ms as i64,
                json(&is.models)
            ],
        ),
        None => tx.execute(
            "DELETE FROM models WHERE worker = ?1 AND profile = ?2",
            [device, profile],
        ),
    }?;
    Ok(())
}

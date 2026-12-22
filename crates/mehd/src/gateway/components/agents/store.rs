use super::{Said, SaidBy};
use crate::{
    gateway::base::{
        Tx,
        db::{Stored, id, json, parse, those_read},
    },
    migrate::Failure,
};
use meh_link::api::agents::ModelsSaid;
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::Harness,
    quota::Reading,
};
use rusqlite::{Transaction, params};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const MODELS: &str = "CREATE TABLE models (
         worker TEXT NOT NULL,
         profile TEXT NOT NULL,
         agent TEXT NOT NULL,
         as_of_ms INTEGER NOT NULL,
         models TEXT NOT NULL,
         PRIMARY KEY (worker, profile)
     ) STRICT, WITHOUT ROWID;";

const COPY: &str = "INSERT OR IGNORE INTO secrets (name, value, since_ms, given)
     SELECT 'key/' || ?1, value, since_ms, given FROM secrets WHERE name = ?2";

pub fn a_key_of_its_own_for_each_profile(tx: &Transaction) -> Result<(), Failure> {
    let profiles = {
        let mut all = tx.prepare("SELECT id, json FROM settings WHERE kind = 'profile'")?;
        let all = all.query_map([], |row| <(String, String)>::try_from(row))?;
        all.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let (mut copied, mut are_all_known) = (BTreeSet::new(), true);
    for (id, text) in profiles {
        let profile = serde_json::from_str(&text).unwrap_or_default();
        if let Some(name) = name_by_a_newer_one(tx, &profile)? {
            tx.execute(COPY, [&id, &name])?;
        }
        match shared_name(&profile) {
            Some(Some(name)) => {
                tx.execute(COPY, [&id, &name])?;
                copied.insert(name);
            }
            Some(None) => {}
            None => are_all_known = false,
        }
    }
    for name in copied.iter().filter(|_| are_all_known) {
        tx.execute("DELETE FROM secrets WHERE name = ?1", [name])?;
    }
    Ok(())
}

fn ending(account: &Value) -> Option<String> {
    let ends = account.get("ends")?.as_str()?.chars();
    let ends: String = ends.filter(char::is_ascii_alphanumeric).collect();
    Some(format!("-key-{ends}"))
}

fn name_by_a_newer_one(tx: &Transaction, profile: &Value) -> Result<Option<String>, Failure> {
    let is_known = |harness: &Value| Harness::deserialize(harness).is_ok();
    let account = profile.get("account");
    let account = account.filter(|its| its.get("type").is_some_and(|of| of == "api_key"));
    let is_newer = profile.get("harness").is_some_and(|its| !is_known(its));
    let Some(ending) = account.and_then(ending).filter(|_| is_newer) else {
        return Ok(None);
    };
    let mut all = tx.prepare("SELECT name FROM secrets")?;
    let all = all.query_map([], |row| row.get::<_, String>(0))?;
    let mut names = all.collect::<rusqlite::Result<Vec<_>>>()?;
    names.retain(|name| {
        let agent = name.strip_suffix(&ending);
        agent.is_some_and(|agent| Harness::IN_MEH.iter().all(|known| known.slug() != agent))
    });
    Ok(names.pop().filter(|_| names.is_empty()))
}

fn shared_name(profile: &Value) -> Option<Option<String>> {
    let harness = Harness::deserialize(profile.get("harness")?).ok()?;
    let account = profile.get("account")?;
    match account.get("type")?.as_str()? {
        "api_key" => {
            let ending = ending(account)?;
            Some(Some(format!("{}{ending}", harness.slug())))
        }
        "subscription" | "chat_gpt" | "agent_platform" | "on_device" => Some(None),
        _ => None,
    }
}

type Row = (String, String, String, i64, String);

pub(super) fn models(tx: &Tx) -> Stored<BTreeMap<ProfileId, SaidBy>> {
    let all = "SELECT worker, profile, agent, as_of_ms, models FROM models";
    let rows: Vec<_> = those_read(tx, "models", all, [], read)?;
    let mut all: BTreeMap<_, SaidBy> = BTreeMap::new();
    for (device, profile, said) in rows {
        all.entry(profile).or_default().insert(device, said);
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
            "INSERT INTO models (worker, profile, agent, as_of_ms, models)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (worker, profile) DO UPDATE SET agent = excluded.agent,
                 as_of_ms = excluded.as_of_ms, models = excluded.models",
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

pub(super) fn forget_models(tx: &Tx, devices: &[DeviceId], profiles: &[ProfileId]) -> Stored<()> {
    for device in devices {
        let forget = "DELETE FROM models WHERE worker = ?1";
        tx.execute(forget, [device.to_string()])?;
    }
    for profile in profiles {
        let forget = "DELETE FROM models WHERE profile = ?1";
        tx.execute(forget, [profile.to_string()])?;
    }
    Ok(())
}

pub(super) fn put_quota(tx: &Tx, profile: ProfileId, readings: &[Reading]) -> Stored<()> {
    let put = "INSERT INTO quotas (profile, readings) VALUES (?1, ?2)
               ON CONFLICT (profile) DO UPDATE SET readings = excluded.readings";
    tx.execute(put, [profile.to_string(), json(&readings)])?;
    Ok(())
}

pub(super) fn forget_quota(tx: &Tx, profile: ProfileId) -> Stored<()> {
    tx.execute(
        "DELETE FROM quotas WHERE profile = ?1",
        [profile.to_string()],
    )?;
    Ok(())
}

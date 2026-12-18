use super::{
    confirm, devices,
    out::Out,
    reach::{self, Reach},
};
use crate::{
    now_ms,
    problem::{Exit, Problem, Result},
    update, words,
};
use meh_link::{
    api::{NewVersion, WorkerCommand, WorkerInfo},
    build::{PART, pack},
    pairing::Bytes,
    release::{KEYS, name as version_name},
};
use meh_proto::id::DeviceId;
use serde_json::{Value, json};
use std::path::Path;

pub enum Whose {
    Own,
    Named(String),
    All,
}

pub fn say(update: &NewVersion, is_automatic: bool, now: u64) -> String {
    let version = version_name(&update.version);
    let problem = update.problem.as_ref();
    let problem = problem.map(|it| it.replace("It went back,", "meh rolled it back,"));
    match (problem, update.by_ms) {
        (Some(problem), _) if update.was_sent => format!("{version} didn't work. {problem}"),
        (Some(problem), _) => format!("{version} is out. {problem}"),
        (None, Some(by)) => format!(
            "{version} installs once nothing's running, or by {} regardless",
            words::when(by, now)
        ),
        (None, None) if is_automatic || update.was_sent => format!("{version} is downloading"),
        (None, None) => format!("{version} is out, waiting for your go-ahead"),
    }
}

fn is_startable(update: &NewVersion) -> bool {
    !(update.was_sent && update.problem.is_some())
}

fn own(reach: &Reach) -> Result<DeviceId> {
    let none = || Problem::usage("this device has the app, but doesn't run mehd");
    let own = reach.own();
    own.ok_or_else(|| none().hint("meh update <device>, or meh update --all"))
}

pub async fn send(device: Option<&str>, from: &Path, out: Out) -> Result<()> {
    let build = update::build_at(from).await.map_err(|error| {
        let file = from.display();
        Problem::from(format!("{file} can't be used: {error}"))
    })?;
    let bytes = tokio::fs::read(from).await?;
    let reach = reach::connect().await?;
    let id = match device {
        Some(name) => reach.device(name)?,
        None => own(&reach)?,
    };
    let name = reach.device_name(id);
    let info = reach.index.workers.get(&id).cloned().unwrap_or_default();
    if !info.online {
        return Err(devices::is_offline(&name, &info));
    }
    let version = build.version.clone();
    let shown = version_name(&version);
    let packed = info.build.as_ref().is_some_and(|running| running.unpacks);
    let is_running = info.build.is_some_and(|running| running.sum == build.sum);
    if is_running {
        out.say(format!("{name} runs {shown} already."));
    } else {
        let begin = WorkerCommand::TakeBuild { build };
        reach.worker::<Value>(id, &begin).await?;
        for (part, bytes) in bytes.chunks(PART).enumerate() {
            let at = (part * PART) as u64;
            let bytes = match packed {
                true => pack(bytes)?,
                false => bytes.to_vec(),
            };
            let bytes = Bytes(bytes);
            let take = WorkerCommand::TakePart { at, bytes, packed };
            reach.worker::<bool>(id, &take).await?;
        }
        out.say(format!(
            "{name} has {shown}, and installs it once nothing's running."
        ));
    }
    out.data(&json!({"device": id, "name": name, "version": version, "sent": !is_running}));
    Ok(())
}

pub async fn run(whose: Whose, check: bool, yes: bool, out: Out) -> Result<()> {
    let reach = reach::connect().await?;
    let wanted: Vec<DeviceId> = match &whose {
        Whose::Named(name) => vec![reach.device(name)?],
        Whose::All => reach.index.workers.keys().copied().collect(),
        Whose::Own => vec![own(&reach)?],
    };
    let newest = newest(&reach).await;
    let info = |id: &DeviceId| {
        let mut info = reach.index.workers.get(id).cloned().unwrap_or_default();
        if *id == reach.gateway() && info.update.is_none() {
            info.update.clone_from(&newest);
        }
        info
    };
    let known: Vec<_> = wanted.iter().map(|id| (*id, info(id))).collect();
    if check {
        return list(&reach, &known, out);
    }
    if let [(id, info)] = known.as_slice()
        && !info.online
    {
        return Err(devices::is_offline(&reach.device_name(*id), info));
    }
    let (ready, away): (Vec<_>, Vec<_>) = known
        .iter()
        .filter(|(_, info)| info.update.as_ref().is_some_and(is_startable))
        .partition(|(_, info)| info.online);
    if ready.is_empty() && away.is_empty() {
        return list(&reach, &known, out);
    }
    let busy = ready.iter().map(|(id, _)| devices::running(&reach, *id));
    let busy: usize = busy.sum();
    if busy > 0 {
        let threads = words::count(busy, "thread");
        let verb = if busy == 1 { "is" } else { "are" };
        let question = format!(
            "{threads} {verb} running there. Updating interrupts what they're doing, and they \
             pick it up afterwards"
        );
        if !confirm(&question, yes)? {
            return Ok(());
        }
    }
    let mut data = vec![];
    let mut failed = vec![];
    let (gateway, reached_through_it): (Vec<_>, Vec<_>) = ready
        .into_iter()
        .partition(|(id, _)| *id == reach.gateway());
    for (id, info) in reached_through_it.into_iter().chain(gateway) {
        let name = reach.device_name(*id);
        let version = info.update.as_ref().map(|update| update.version.clone());
        match reach.worker::<Value>(*id, &WorkerCommand::Update).await {
            Ok(_) => {
                let version = version.unwrap_or_default();
                out.say(format!("{name} is updating to {}.", version_name(&version)));
                data.push(json!({"device": id, "name": name, "version": version}));
            }
            Err(problem) => failed.push((name, problem)),
        }
    }
    for (id, info) in away {
        let name = reach.device_name(*id);
        failed.push((name.clone(), devices::is_offline(&name, info)));
    }
    out.data(&data);
    match failed.as_slice() {
        [] => Ok(()),
        [(_, one)] => Err(one.clone()),
        many => {
            let names: Vec<_> = many.iter().map(|(name, _)| name.clone()).collect();
            let is_away = many.iter().all(|(_, why)| why.exit == Exit::Unreachable);
            let exit = if is_away {
                Exit::Unreachable
            } else {
                Exit::Failed
            };
            let text = format!("{} couldn't be updated", words::all(&names));
            let why = many
                .iter()
                .map(|(name, why)| format!("{name}: {}", why.text));
            Err(Problem::new(exit, text).details(why))
        }
    }
}

async fn newest(reach: &Reach) -> Option<NewVersion> {
    let look = WorkerCommand::LookForUpdate;
    let found: Result<Option<String>> = reach.worker(reach.gateway(), &look).await;
    let version = found.ok()??;
    Some(NewVersion {
        version,
        ..NewVersion::default()
    })
}

fn list(reach: &Reach, known: &[(DeviceId, WorkerInfo)], out: Out) -> Result<()> {
    let is_automatic = !reach.index.state.no_updates;
    let mut data = vec![];
    let mut rows = vec![];
    for (id, info) in known {
        let name = reach.device_name(*id);
        let next = match &info.update {
            Some(update) => say(update, is_automatic, now_ms()),
            None => "nothing newer that it knows of".to_owned(),
        };
        rows.push(vec![name.clone(), version_name(&info.release), next]);
        data.push(json!({
            "device": id, "name": name, "release": info.release, "update": info.update,
            "online": info.online,
        }));
    }
    out.table(&rows);
    out.data(&data);
    let is_none = known.iter().all(|(_, info)| info.update.is_none());
    if is_none && KEYS.is_none() {
        out.say(
            "You built this one, so it doesn't look for updates. An app you built with a newer mehd can update it.",
        );
    } else if is_none {
        out.say("Your gateway checks every few hours, and it just did.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_says_what_it_waits_for() {
        let now = 1_797_307_202_000;
        let update = |by_ms, problem: Option<&str>| NewVersion {
            version: "0.4.3".into(),
            by_ms,
            problem: problem.map(str::to_owned),
            was_sent: false,
            sum: String::new(),
        };
        assert_eq!(
            say(&update(None, None), false, now),
            "0.4.3 is out, waiting for your go-ahead"
        );
        assert_eq!(say(&update(None, None), true, now), "0.4.3 is downloading");
        let waiting = say(&update(Some(now), None), true, now);
        assert!(waiting.starts_with("0.4.3 installs once nothing's running, or by "));
        let failed = say(&update(None, Some("Update failed: no network")), true, now);
        assert_eq!(failed, "0.4.3 is out. Update failed: no network");
        let crashed = Some("It went back, because it crashed");
        assert_eq!(
            say(&update(None, crashed), true, now),
            "0.4.3 is out. meh rolled it back, because it crashed"
        );
    }
}

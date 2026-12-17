use super::{
    confirm, devices,
    out::Out,
    reach::{self, Reach},
};
use crate::{
    now_ms,
    problem::{Exit, Problem, Result},
    words,
};
use meh_link::{
    api::{NewVersion, WorkerCommand, WorkerInfo},
    release::{KEYS, name as version_name},
};
use meh_proto::id::DeviceId;
use serde_json::{Value, json};

pub enum Whose {
    Own,
    Named(String),
    All,
}

pub fn say(update: &NewVersion, is_automatic: bool, now: u64) -> String {
    let version = version_name(&update.version);
    match (&update.problem, update.by_ms) {
        (Some(problem), _) if update.was_sent => format!("{version} didn't work. {problem}"),
        (Some(problem), _) => format!("{version} is out, but: {problem}"),
        (None, Some(by)) => format!(
            "{version} starts once nothing is running, or by {} at the latest",
            words::when(by, now)
        ),
        (None, None) if is_automatic || update.was_sent => format!("{version} is on its way"),
        (None, None) => format!("{version} is out, and waits for you to say so"),
    }
}

fn is_startable(update: &NewVersion) -> bool {
    !(update.was_sent && update.problem.is_some())
}

pub async fn run(whose: Whose, check: bool, yes: bool, out: Out) -> Result<()> {
    let reach = reach::connect().await?;
    let wanted: Vec<DeviceId> = match &whose {
        Whose::Named(name) => vec![reach.device(name)?],
        Whose::All => reach.index.workers.keys().copied().collect(),
        Whose::Own => {
            let none = || Problem::usage("this device has the app, but doesn't run mehd");
            let own = reach.own();
            vec![own.ok_or_else(|| none().hint("meh update <device>, or meh update --all"))?]
        }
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
                out.say(format!(
                    "{name} is getting {}, and starts it right after.",
                    version_name(&version)
                ));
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
            None => "no newer version that it knows of".to_owned(),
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
            "This is a build of your own, and those don't look for updates. An app that \
             comes with a newer mehd sends it.",
        );
    } else if is_none {
        out.say("Your gateway looks for one every few hours, and just did.");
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
            "0.4.3 is out, and waits for you to say so"
        );
        assert_eq!(say(&update(None, None), true, now), "0.4.3 is on its way");
        let waiting = say(&update(Some(now), None), true, now);
        assert!(waiting.starts_with("0.4.3 starts once nothing is running, or by "));
        let failed = say(
            &update(None, Some("Couldn't get it: no network")),
            true,
            now,
        );
        assert_eq!(failed, "0.4.3 is out, but: Couldn't get it: no network");
    }
}

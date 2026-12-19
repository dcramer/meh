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
    api::{
        AskedUpdate, Handout, NewVersion, Step as Handing, UpdateDevices, WorkerInfo, for_worker,
    },
    release::{KEYS, name as version_name},
};
use meh_proto::id::DeviceId;
use serde_json::json;
use std::collections::BTreeMap;

pub enum Whose {
    Own,
    Named(String),
    All,
}

pub fn say(update: &NewVersion, is_automatic: bool, now: u64) -> String {
    let version = version_name(&update.version);
    match (update.failure(is_automatic), update.by_ms) {
        (Some(failure), _) => failure.trim_end_matches('.').to_owned(),
        (None, Some(by)) => format!(
            "{version} installs once nothing's running, or by {} regardless",
            words::when(by, now)
        ),
        (None, None) if is_automatic || update.was_sent => format!("{version} is downloading"),
        (None, None) => format!("{version} is out, waiting for your go-ahead"),
    }
}

fn is_startable(update: &NewVersion) -> bool {
    !update.is_given_up()
}

pub fn own(reach: &Reach) -> Result<DeviceId> {
    let none = || Problem::usage("this device has the app, but doesn't run mehd");
    let own = reach.own();
    own.ok_or_else(|| none().hint("meh update <device>, or meh update --all"))
}

fn say_handout(reach: &Reach, handout: &Handout, now: u64) -> String {
    let version = version_name(&handout.version);
    let after = handout.after.map(|id| reach.device_name(id));
    let what = match (handout.step, after) {
        (Handing::Arriving, _) => {
            format!(
                "{version} is on its way to your gateway, {}%",
                handout.percent
            )
        }
        (Handing::Sending, _) => format!("{version} is on its way, {}%", handout.percent),
        (Handing::Ready, _) => format!("{version} is ready, waiting for your go-ahead"),
        (_, Some(after)) => format!("gets {version} after {after}"),
        _ if handout.problem.is_some() => format!("{version} couldn't be sent"),
        _ if handout.again_ms.is_some() => format!("{version} was cut off"),
        _ => format!("{version} is next"),
    };
    let why = handout
        .problem
        .as_deref()
        .map(|why| why.trim_end_matches('.').to_owned());
    let again = handout
        .again_ms
        .map(|at| format!("Next try: {}", words::when(at, now)));
    let all = [Some(what), why, again].into_iter().flatten();
    all.collect::<Vec<_>>().join(". ")
}

fn handout(reach: &Reach, id: DeviceId) -> Option<&Handout> {
    reach.index.handouts.as_ref()?.get(&id)
}

async fn ask(reach: &Reach, devices: Vec<DeviceId>) -> Result<BTreeMap<DeviceId, AskedUpdate>> {
    if reach.index.handouts.is_some() {
        return reach.post("/v1/updates", &UpdateDevices { devices }).await;
    }
    let mut answers = BTreeMap::new();
    let (gateway, others): (Vec<_>, Vec<_>) =
        devices.into_iter().partition(|id| *id == reach.gateway());
    for id in others.into_iter().chain(gateway) {
        let started = reach.worker(id, for_worker::Update {}).await;
        let answer = AskedUpdate {
            now: started.is_ok(),
            problem: started.err().map(|problem| problem.text),
            ..AskedUpdate::default()
        };
        answers.insert(id, answer);
    }
    Ok(answers)
}

pub async fn run(whose: Whose, check: bool, yes: bool, out: Out) -> Result<()> {
    let reach = match whose {
        Whose::Own => reach::connect_for_itself().await?,
        Whose::Named(_) | Whose::All => reach::connect().await?,
    };
    let wanted: Vec<DeviceId> = match &whose {
        Whose::Named(name) => vec![reach.device(name)?],
        Whose::All => reach.index.workers.keys().copied().collect(),
        Whose::Own => vec![own(&reach)?],
    };
    let newest = newest(&reach).await;
    let info = |id: &DeviceId| {
        let mut info = reach.index.workers.get(id).cloned().unwrap_or_default();
        if *id == reach.gateway() && info.update.next.is_none() {
            info.update.next.clone_from(&newest);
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
    let starts = |info: &WorkerInfo| info.update.next.as_ref().is_some_and(is_startable);
    let has_one = |id| {
        let waits = [Handing::Ready, Handing::Waiting];
        handout(&reach, id).is_some_and(|it| waits.contains(&it.step))
    };
    let (ready, away): (Vec<_>, Vec<_>) = known
        .iter()
        .filter(|(id, info)| starts(info) || has_one(*id))
        .partition(|(_, info)| info.online);
    if ready.is_empty() && away.is_empty() {
        return list(&reach, &known, out);
    }
    let starting = ready
        .iter()
        .filter(|(id, info)| starts(info) && !has_one(*id));
    let busy: usize = starting.map(|(id, _)| devices::running(&reach, *id)).sum();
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
    let mut answers = match ready.is_empty() {
        true => BTreeMap::new(),
        false => ask(&reach, ready.iter().map(|(id, _)| *id).collect()).await?,
    };
    for (id, info) in ready {
        let name = reach.device_name(*id);
        let answer = answers.remove(id).unwrap_or_default();
        if let Some(problem) = answer.problem {
            failed.push((name, Problem::from(problem)));
            continue;
        }
        let known = info
            .update
            .next
            .as_ref()
            .map(|update| update.version.clone());
        let known = known.unwrap_or_default();
        let version = Some(answer.version).filter(|version| !version.is_empty());
        let version = version.unwrap_or(known);
        let shown = version_name(&version);
        let after = answer.after.map(|after| reach.device_name(after));
        out.say(match (answer.now, after) {
            (true, _) => format!("{name} is updating to {shown}."),
            (false, Some(after)) => {
                format!("{name} gets {shown} after {after}, once nothing's running.")
            }
            (false, None) => format!("{name} gets {shown}, once nothing's running."),
        });
        data.push(json!({
            "device": id, "name": name, "version": version, "now": answer.now,
            "after": answer.after,
        }));
    }
    for (id, info) in away {
        let name = reach.device_name(*id);
        match handout(&reach, *id).filter(|it| it.step == Handing::Waiting) {
            Some(its) => {
                let version = version_name(&its.version);
                out.say(format!("{name} is off, and gets {version} once it's back."));
            }
            None => failed.push((name.clone(), devices::is_offline(&name, info))),
        }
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
    let look = for_worker::LookForUpdate {};
    let found: Result<Option<String>> = reach.worker(reach.gateway(), look).await;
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
        let handout = handout(reach, *id);
        let next = match (handout, &info.update.next) {
            (Some(handout), _) => say_handout(reach, handout, now_ms()),
            (None, Some(update)) => say(update, is_automatic, now_ms()),
            (None, None) => "nothing newer that it knows of".to_owned(),
        };
        rows.push(vec![name.clone(), version_name(&info.update.release), next]);
        data.push(json!({
            "device": id, "name": name, "release": info.update.release, "update": info.update.next,
            "online": info.online, "handout": handout,
        }));
    }
    out.table(&rows);
    out.data(&data);
    let is_none = known
        .iter()
        .all(|(id, info)| info.update.next.is_none() && handout(reach, *id).is_none());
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
            ..NewVersion::default()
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
        let crashed = NewVersion {
            rolled_back: Some("crashed".into()),
            ..update(None, None)
        };
        let failure = crashed.failure(true).unwrap();
        assert_eq!(format!("{}.", say(&crashed, true, now)), failure);
    }
}

use super::{
    devices,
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
        AskedUpdate, Index, NewVersion, WorkerInfo,
        devices::DeviceState,
        updates::{
            Again, Failing, LookForRelease, UpdateDevices, UpdateItself, UpdateState, Updating,
        },
    },
    release::{Channel, Keys, name as version_name},
};
use meh_proto::id::DeviceId;
use serde_json::json;
use std::collections::BTreeMap;

pub enum Whose {
    Own,
    Named(String),
    All,
}

pub fn say(is: &Updating, name_of: impl Fn(DeviceId) -> String, now: u64) -> Option<String> {
    let next_try = |at| format!("Next try: {}", words::when(at, now));
    let its = version_name(is.version()?);
    Some(match is {
        Updating::Ready { .. } => format!("{its} is ready, waiting for your go-ahead"),
        Updating::Installs { .. } => format!("{its} is installing"),
        Updating::Restarting { version } if version.is_empty() => return None,
        Updating::Restarting { .. } => format!("{its} is installing"),
        Updating::Arriving { percent, .. } => {
            format!("{its} is on its way to your gateway, {percent}%")
        }
        Updating::Sending { percent, .. } => format!("{its} is on its way, {percent}%"),
        Updating::Waits {
            after, again_ms, ..
        } => match (after, again_ms) {
            (Some(after), None) => format!("gets {its} after {}", name_of(*after)),
            (Some(after), Some(again)) => {
                let after = name_of(*after);
                format!("gets {its} after {after}. {}", next_try(*again))
            }
            (None, Some(again)) => format!("{its} was cut off. {}", next_try(*again)),
            (None, None) => format!("gets {its} soon"),
        },
        Updating::Failed {
            how: Failing::NotSent,
            again: Some(Again::At { at_ms }),
            ..
        } => format!("{}. {}", failure(is)?, next_try(*at_ms)),
        Updating::Failed { .. } => failure(is)?,
        Updating::Proving | Updating::Blocked { .. } | Updating::Unknown => return None,
    })
}

fn failure(is: &Updating) -> Option<String> {
    Some(is.failure()?.trim_end_matches('.').to_owned())
}

fn could_start(Known { info, update, .. }: &Known) -> bool {
    let is_given_up = || {
        let new = info.update.next.as_ref();
        new.is_some_and(NewVersion::is_given_up)
    };
    let Some(update) = update else { return false };
    match &update.is {
        Updating::Failed { how, .. } => *how == Failing::NotSent || !is_given_up(),
        Updating::Ready { .. } | Updating::Installs { .. } | Updating::Waits { .. } => true,
        _ => false,
    }
}

pub fn own(reach: &Reach) -> Result<DeviceId> {
    let none = || Problem::usage("this device has the app, but doesn't run mehd");
    let own = reach.own();
    own.ok_or_else(|| none().hint("meh update <device>, or meh update --all"))
}

async fn ask(reach: &Reach, devices: Vec<DeviceId>) -> Result<BTreeMap<DeviceId, AskedUpdate>> {
    if reach.knows_every_device() {
        return reach.ask(UpdateDevices { devices }).await;
    }
    let asked = reach.ask(UpdateItself {}).await?;
    Ok(devices.into_iter().zip([asked]).collect())
}

pub async fn run(whose: Whose, check: bool, out: Out) -> Result<()> {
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
    let about = |id: &DeviceId| {
        let info = reach.index.workers.get(id).cloned().unwrap_or_default();
        let is_out = newest.clone().filter(|_| *id == reach.gateway());
        let update = reach.index.update_of(*id).or(is_out);
        Known {
            id: *id,
            its: reach.index.device(*id).into_owned(),
            info,
            update,
        }
    };
    let known: Vec<_> = wanted.iter().map(about).collect();
    if check {
        return list(&reach, &known, out);
    }
    if let [Known { id, its, .. }] = known.as_slice()
        && !its.is_online()
    {
        return Err(devices::isnt_there(&reach.device_name(*id), its));
    }
    let (ready, away): (Vec<_>, Vec<_>) = known
        .iter()
        .filter(|it| could_start(it))
        .partition(|it| it.its.is_online());
    if ready.is_empty() && away.is_empty() {
        return list(&reach, &known, out);
    }
    let mut data = vec![];
    let mut failed = vec![];
    let mut answers = match ready.is_empty() {
        true => BTreeMap::new(),
        false => ask(&reach, ready.iter().map(|it| it.id).collect()).await?,
    };
    for Known { id, update, .. } in ready {
        let name = reach.device_name(*id);
        let answer = answers.remove(id).unwrap_or_default();
        if let Some(problem) = answer.problem {
            failed.push((name, Problem::from(problem)));
            continue;
        }
        let known = update.as_ref().and_then(|update| update.is.version());
        let known = known.unwrap_or_default().to_owned();
        let version = Some(answer.version).filter(|version| !version.is_empty());
        let version = version.unwrap_or(known);
        let shown = version_name(&version);
        let after = answer.after.map(|after| reach.device_name(after));
        out.say(match (answer.now, after) {
            (true, _) => format!("{name} is updating to {shown}."),
            (false, Some(after)) => format!("{name} gets {shown} after {after}."),
            (false, None) => format!("{name} gets {shown}."),
        });
        data.push(json!({
            "device": id, "name": name, "version": version, "now": answer.now,
            "after": answer.after,
        }));
    }
    for Known {
        id, its, update, ..
    } in away
    {
        let name = reach.device_name(*id);
        match update.as_ref().map(|update| &update.is) {
            Some(
                Updating::Waits { version, .. }
                | Updating::Failed {
                    version,
                    how: Failing::NotSent,
                    ..
                },
            ) => {
                let version = version_name(version);
                out.say(format!("{name} is off, and gets {version} once it's back."));
            }
            _ => failed.push((name.clone(), devices::isnt_there(&name, its))),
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

struct Known {
    id: DeviceId,
    its: DeviceState,
    info: WorkerInfo,
    update: Option<UpdateState>,
}

async fn newest(reach: &Reach) -> Option<UpdateState> {
    let version = reach.ask(LookForRelease {}).await.ok()??;
    Some(UpdateState {
        is: Updating::Waits {
            version,
            after: None,
            again_ms: None,
        },
        ..UpdateState::default()
    })
}

pub fn why_not(index: &Index, id: DeviceId) -> Option<String> {
    let by = index.update_of(id)?.is.blocked()?;
    let why = by.why(index.state.followed_channel());
    let why = why.trim_end_matches('.');
    (!why.is_empty()).then(|| why.to_owned())
}

fn list(reach: &Reach, known: &[Known], out: Out) -> Result<()> {
    let channel = reach.index.state.followed_channel();
    let mut data = vec![];
    let mut rows = vec![];
    for Known {
        id,
        its,
        info,
        update,
    } in known
    {
        let name = reach.device_name(*id);
        let next = update.as_ref();
        let next = next.and_then(|it| say(&it.is, |id| reach.device_name(id), now_ms()));
        let next = next.or_else(|| why_not(&reach.index, *id));
        let next = next.unwrap_or_else(|| "nothing newer that it knows of".to_owned());
        rows.push(vec![name.clone(), version_name(&info.update.release), next]);
        data.push(json!({
            "device": id, "name": name, "release": info.update.release, "online": its.is_online(),
            "update": update,
        }));
    }
    out.table(&rows);
    out.data(&data);
    let is_none = known.iter().all(|it| it.update.is_none());
    if let Some(newer) = &reach.index.newer {
        let (its, to) = (version_name(&newer.version), newer.channel.name());
        out.say(format!(
            "{its} is newer than your build. Switch to {to} in the app, or install a newer build."
        ));
    } else if is_none && channel == Channel::Dev {
        out.say("You're on Dev, so your devices only get what you install.");
    } else if is_none && Keys::BUILT_IN.is_some() {
        out.say("Your gateway checks every few hours, and it just did.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::devices::DeviceIs;

    #[test]
    fn whats_given_up_there_isnt_asked_for_again_also_while_its_off() {
        let known = |online, how| {
            let its = DeviceState {
                is: match online {
                    true => DeviceIs::Online,
                    false => DeviceIs::Offline,
                },
                ..DeviceState::default()
            };
            let mut info = WorkerInfo::default();
            info.update.next = Some(NewVersion {
                version: "0.4.3-dev.7".into(),
                rolled_back: Some("crashed".into()),
                ..NewVersion::default()
            });
            let is = Updating::Failed {
                version: "0.4.3".into(),
                how,
                why: "crashed".into(),
                again: None,
                at_ms: None,
            };
            let update = Some(UpdateState {
                is,
                can: None,
                when_its_back: !online,
            });
            let id = DeviceId::made_at(1);
            Known {
                id,
                its,
                info,
                update,
            }
        };
        for online in [true, false] {
            assert!(!could_start(&known(online, Failing::RolledBack)));
            assert!(could_start(&known(online, Failing::NotSent)));
        }
    }

    #[test]
    fn an_update_says_what_it_waits_for() {
        let update = |problem: Option<&str>| NewVersion {
            version: "0.4.3".into(),
            problem: problem.map(str::to_owned),
            again_ms: problem.map(|_| 7),
            ..NewVersion::default()
        };
        let said = |new: &NewVersion, is_automatic| {
            let is = Updating::by_itself(new, is_automatic);
            say(&is, |_| "atlas".to_owned(), 0).unwrap()
        };
        assert_eq!(said(&update(None), false), "0.4.3 is installing");
        let failed = said(&update(Some("Update failed: the disk is full")), true);
        let full = "0.4.3 is out. Update failed: the disk is full. It'll try again within a day";
        assert_eq!(failed, full);
        let crashed = NewVersion {
            rolled_back: Some("crashed".into()),
            ..update(None)
        };
        let failure = "0.4.3 crashed, so meh rolled it back. It'll try again within a day";
        assert_eq!(said(&crashed, true), failure);

        let handed = |after: Option<u64>, again_ms| {
            let is = Updating::Waits {
                version: "0.4.3".into(),
                after: after.map(DeviceId::made_at),
                again_ms,
            };
            say(&is, |_| "atlas".to_owned(), 0).unwrap()
        };
        assert_eq!(handed(Some(1), None), "gets 0.4.3 after atlas");
        assert_eq!(handed(None, None), "gets 0.4.3 soon");
        assert!(handed(None, Some(9)).starts_with("0.4.3 was cut off. Next try: "));
        let not_sent = Updating::Failed {
            version: "0.4.3".into(),
            how: Failing::NotSent,
            why: "The disk is full.".into(),
            again: Some(Again::At { at_ms: 9 }),
            at_ms: None,
        };
        let not_sent = say(&not_sent, |_| String::new(), 0).unwrap();
        let why = "0.4.3 couldn't be sent. The disk is full. Next try: ";
        assert!(not_sent.starts_with(why), "{not_sent}");
    }
}

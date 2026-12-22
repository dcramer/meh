#[cfg(test)]
mod tests;

use super::errands::{Errand, Handed, Job, hands_over};
use crate::{
    gateway::{
        Gateway, Result,
        shared::{access::Caller, api::Routes},
    },
    log_error,
};
use meh_link::{
    answer::read,
    api::{
        Index,
        extensions::{ExtensionOn, SetUpExtension, SetsUp, SetupBegun, SetupIs, set_up_by},
        for_worker, order,
    },
};
use meh_proto::{
    extension::{ours_in, ready_tag},
    id::{DeviceId, ThreadId},
};
use std::{collections::BTreeMap, time::Duration};
use tokio::task::JoinSet;
use tracing::Instrument as _;

const CHECKED_WITHIN: Duration = Duration::from_secs(15);

type Checked = BTreeMap<DeviceId, ExtensionOn>;

pub fn routes() -> Routes {
    Routes::default().on(set_up_extension)
}

fn already_at_it(index: &Index, extension: &str) -> BTreeMap<DeviceId, ThreadId> {
    let all = set_up_by(index, extension).into_iter();
    let all = all.filter(|(_, its)| its.is != SetupIs::Stopped);
    all.map(|(device, its)| (device, its.thread)).collect()
}

fn to_check(index: &Index, extension: &str) -> Checked {
    let at_it = already_at_it(index, extension);
    let state = index.extension(extension);
    let there = state.chosen().filter(|(id, its)| {
        index.device(*id).is_online() && its.is != ExtensionOn::READY && !at_it.contains_key(id)
    });
    there.map(|(id, its)| (id, its.is.clone())).collect()
}

async fn check(gateway: &Gateway, caller: &Caller, extension: &str, known: Checked) -> Checked {
    let mut checking = JoinSet::new();
    for (device, known) in known {
        let (gateway, caller) = (gateway.clone(), caller.clone());
        let extension = extension.to_owned();
        let command = for_worker::CheckExtension { extension }.into();
        let checks = async move {
            let what = order::Worker { command }.into();
            let told = gateway.ask_device(&caller, device, None, what, CHECKED_WITHIN);
            let there = told
                .await
                .and_then(|said| Ok(read::<for_worker::CheckExtension>(said)?));
            let there = log_error("couldn't check a device before it's set up", there);
            let now = there.flatten().map(|there| ExtensionOn::of(&there));
            (device, now.unwrap_or(known))
        };
        checking.spawn(checks.in_current_span());
    }
    checking.join_all().await.into_iter().collect()
}

fn errand(index: &Index, extension: &str, checked: &Checked) -> Errand {
    let jobs = checked.iter().filter_map(|(device, is)| {
        let (what, how) = is.could_be_set_up()?;
        let why = match is.is_ready() {
            true => format!("it works, but this could be better: {what}."),
            false => format!("it needs {what}."),
        };
        let device = *device;
        Some(Job { device, why, how })
    });
    let jobs: Vec<_> = jobs.collect();
    let kept = index.state.extensions.get(extension);
    let ours = kept.and_then(|kept| ours_in(&kept.manifest).ok());
    let name = ours.map_or_else(|| extension.to_owned(), |ours| ours.shown_as().name.clone());
    let sets_up = SetsUp {
        extension: extension.to_owned(),
        installation: index.state.installation(extension),
        devices: jobs.iter().map(|job| job.device).collect(),
    };
    Errand {
        does: format!("Set up {name}"),
        jobs,
        is_done: format!(
            "meh checks a device again after each turn there. Once it's set up, device_list shows \
             the tag `{}` for it.",
            ready_tag(extension)
        ),
        notes: sets_up.notes(),
    }
}

pub async fn set_up_extension(
    gateway: Gateway,
    caller: Caller,
    asked: SetUpExtension,
) -> Result<SetupBegun> {
    let SetUpExtension { extension, thread } = asked;
    let extension = extension.as_str();
    let (is_there, known) = gateway.with(|core| {
        let view = core.view();
        let is_there = view.index().threads.contains_key(&thread);
        (is_there, to_check(view.index(), extension))
    });
    if is_there {
        return Ok(SetupBegun::Started { thread });
    }
    let mut checked = check(&gateway, &caller, extension, known).await;
    let (errand, at_it) = gateway.with(|core| {
        let view = core.view();
        let at_it = already_at_it(view.index(), extension);
        checked.retain(|device, _| !at_it.contains_key(device));
        (errand(view.index(), extension, &checked), at_it)
    });
    if errand.jobs.is_empty() {
        let thread = at_it.into_values().next_back();
        return Ok(thread.map_or(SetupBegun::Ready, |thread| SetupBegun::Started { thread }));
    }
    let handed = hands_over(&gateway, &caller, thread, errand).await?;
    Ok(match handed {
        Handed::Over => SetupBegun::Started { thread },
        Handed::SignsIn { device, profile } => SetupBegun::SignsIn { device, profile },
        Handed::NoProfile { device } => SetupBegun::NoProfile { device },
    })
}

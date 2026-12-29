use super::{archived::list_archived, metrics::load_of};
use crate::{
    Gateway, Result, now_ms,
    shared::{
        access::Caller,
        api::{DeviceRelay, Routes},
        legacy_chats,
    },
};
use meh_link::{
    api::{
        WorkerInfo,
        devices::{GetCloneFolders, GetDebugReport, GetLoad, GetReport, UseCloneFolder},
        gateway_rpc,
        worker_commands::{CloneTo, DebugReport, Diagnose, KnownCloneFolders},
    },
    release::VERSION,
    rpc::read,
    system_load::LoadReport,
};
use meh_proto::id::DeviceId;
use std::time::Duration;
use tokio::task::JoinSet;
use tracing::Instrument;

pub const REPORTS_WITHIN: Duration = Duration::from_secs(10);

pub fn routes() -> Routes {
    Routes::default()
        .on(get_load)
        .on(list_archived)
        .relay::<GetReport, _>()
        .relay::<GetCloneFolders, _>()
        .relay::<UseCloneFolder, _>()
        .on(get_debug_report)
}

pub async fn get_load(gateway: Gateway, _: Caller, asked: GetLoad) -> Result<LoadReport> {
    gateway.with(|core| {
        let view = core.view();
        let mut report = load_of(&view, asked.device, now_ms())?;
        let not_listed = &mut report.not_on_the_list;
        not_listed.retain(|_, its| its.target.is_shown_if(asked.knows_spaces));
        legacy_chats::reply_as_known(asked.knows_chats, not_listed);
        Ok(report)
    })
}

impl DeviceRelay for GetReport {
    type Command = Diagnose;

    fn device(&self) -> DeviceId {
        self.device
    }

    fn command(&self) -> Diagnose {
        Diagnose {}
    }
}

impl DeviceRelay for GetCloneFolders {
    type Command = KnownCloneFolders;

    fn device(&self) -> DeviceId {
        self.device
    }

    fn command(&self) -> KnownCloneFolders {
        KnownCloneFolders {}
    }
}

impl DeviceRelay for UseCloneFolder {
    type Command = CloneTo;

    fn device(&self) -> DeviceId {
        self.device
    }

    fn command(&self) -> CloneTo {
        CloneTo {
            folder: self.folder.clone(),
            move_repos: self.move_repos,
        }
    }
}

pub async fn get_debug_report(
    gateway: Gateway,
    caller: Caller,
    _: GetDebugReport,
) -> Result<String> {
    let devices: Vec<_> = gateway.with(|core| {
        let view = core.view();
        let index = view.index();
        let named =
            |(id, info): (&DeviceId, &WorkerInfo)| (index.state.device_name(*id), *id, info.online);
        index.workers.iter().map(named).collect()
    });
    let mut asking = JoinSet::new();
    for (name, device, is_online) in devices {
        let (gateway, caller) = (gateway.clone(), caller.clone());
        let reports = async move {
            if !is_online {
                return (name, "Offline".to_owned());
            }
            let command = DebugReport {}.into();
            let what = gateway_rpc::Worker { command }.into();
            let said = gateway.ask_device(&caller, device, None, what, REPORTS_WITHIN);
            let said = said.await.and_then(|said| Ok(read::<DebugReport>(said)?));
            (name, said.unwrap_or_else(|why| format!("No report: {why}")))
        };
        asking.spawn(reports.in_current_span());
    }
    let mut reports = asking.join_all().await;
    reports.sort();
    let mut parts = vec![format!("meh gateway {VERSION}")];
    parts.extend(
        reports
            .into_iter()
            .map(|(name, said)| format!("== {name}\n{said}")),
    );
    Ok(parts.join("\n\n"))
}

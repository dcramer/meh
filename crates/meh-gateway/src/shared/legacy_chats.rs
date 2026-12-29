#[cfg(test)]
mod tests;

use crate::{Gateway, View};
use meh_link::{
    api::{GatewayRequest, Report, mcp},
    legacy_chats::{Retarget, as_chat_in, as_project},
    shared::State,
};
use meh_proto::{id::ChatId, thread::ThreadTarget};
use std::collections::BTreeSet;

pub fn order_as_known(worker: mcp::Links, what: &mut GatewayRequest) {
    if !worker.knows_chats {
        what.chats_to_projects();
    }
}

pub fn normalize_report(state: &State, report: &mut Report) {
    let mut chats = state.chat_ids();
    if let Report::Hello { projects, .. } = report {
        let legacy = projects.iter().filter(|(_, its)| its.is_for_chats);
        let legacy = legacy.filter(|(id, _)| !state.projects.contains_key(id));
        chats.extend(legacy.map(|(id, _)| ChatId::from_project(*id)));
    }
    if matches!(
        report,
        Report::Hello { .. } | Report::Thread { .. } | Report::Ask { .. }
    ) {
        report.retarget(&as_chat_in(&chats));
    }
}

pub fn reply_as_known(knows_chats: bool, reply: &mut impl Retarget) {
    if !knows_chats {
        reply.retarget(&as_project);
    }
}

pub fn chat_ids(gateway: &Gateway) -> BTreeSet<ChatId> {
    gateway.with(|core| core.view().index().state.chat_ids())
}

pub fn resolve_targets(view: &View, asked: &mut impl Retarget) {
    let state = &view.index().state;
    asked.retarget(&|target: ThreadTarget| state.resolve_target(target));
}

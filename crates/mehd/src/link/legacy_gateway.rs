#[cfg(test)]
mod tests;

use meh_link::{
    api::{GatewayRequest, KnownProject, Linked, Report},
    legacy_chats::{Retarget, as_project},
    shared::{ChatRoom, State},
};
use meh_proto::id::ChatId;
use std::collections::BTreeSet;

#[derive(Default)]
pub struct LegacyGateway {
    chats_in_threads: BTreeSet<ChatId>,
}

impl LegacyGateway {
    pub fn for_link(linked: &Linked) -> Option<Self> {
        (!linked.knows_chats).then(Self::default)
    }

    pub fn report_as_known(&mut self, state: &State, report: &mut Report) {
        if let Report::Threads { threads, .. } | Report::Hello { threads, .. } = report {
            let chats = threads.values().filter_map(|(target, _)| target.chat());
            self.chats_in_threads.extend(chats);
        }
        if let Report::Hello { projects, .. } = report {
            for chat in std::mem::take(&mut self.chats_in_threads) {
                let room = state.chats.get(&chat).cloned().unwrap_or_default();
                projects
                    .entry(chat.as_project())
                    .or_insert_with(|| as_known_project(&room));
            }
        }
        report.retarget(&as_project);
    }
}

fn as_known_project(room: &ChatRoom) -> KnownProject {
    KnownProject {
        name: room.name(),
        remote: None,
        is_for_chats: true,
        is_folder: false,
    }
}

pub fn normalize_order(state: &State, what: &mut GatewayRequest) {
    what.projects_to_chats(&state.chat_ids());
}

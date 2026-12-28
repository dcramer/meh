use crate::{GitHub, Thread, ThreadInList};
use meh_link::{
    api::{Listed, Threads},
    shared::State,
};
use meh_proto::id::ThreadId;

impl Thread {
    pub fn from_listed(id: ThreadId, listed: &Listed, state: &State) -> Self {
        let project = state.projects.get(&listed.project);
        let repository = project.and_then(|project| project.on_github());
        Self {
            id,
            title: listed.summary.title.clone(),
            project: project.map(|it| it.name.clone()).unwrap_or_default(),
            is_chat: project.is_some_and(|it| it.is_for_chats),
            pull_request: listed.summary.pr.clone(),
            github: repository.map(|repository| GitHub { repository }),
            notes: listed.summary.notes.clone(),
            choices: project.map(|it| it.choices.clone()).unwrap_or_default(),
        }
    }
}

impl ThreadInList {
    fn from_listed(id: ThreadId, listed: &Listed) -> Self {
        Self {
            id,
            title: listed.summary.title.clone(),
            parent: listed.summary.parent,
            state: listed.status.is,
        }
    }

    pub fn from_ids(threads: Vec<ThreadId>, all: &Threads) -> Vec<Self> {
        let threads = threads.into_iter();
        let known = threads.filter_map(|id| Some(Self::from_listed(id, all.get(&id)?)));
        known.collect()
    }
}

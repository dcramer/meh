use crate::{GitHub, Thread, ThreadInList};
use meh_link::{
    api::{Listed, Threads},
    shared::State,
};
use meh_proto::id::ThreadId;
use std::{borrow::Cow, collections::BTreeMap};

impl Thread {
    pub fn from_listed(id: ThreadId, listed: &Listed, state: &State) -> Self {
        Self::from_listed_for_extension(id, listed, state, None)
    }

    pub fn from_listed_for_extension(
        id: ThreadId,
        listed: &Listed,
        state: &State,
        extension: Option<&str>,
    ) -> Self {
        let name = Some(listed.target).filter(|its| its.space().is_none());
        let name = name.and_then(|its| state.target_name(its));
        let repository = state.github_repository_for(listed.target, extension);
        Self {
            id,
            title: listed.summary.title.clone(),
            project: name.map(Cow::into_owned).unwrap_or_default(),
            is_chat: listed.target.is_chat(),
            pull_request: listed.summary.pr.clone(),
            github: repository.map(|repository| GitHub { repository }),
            options: std::collections::BTreeMap::new(),
            notes: listed.summary.notes.clone(),
            choices: state.choices_of(listed.target).cloned().unwrap_or_default(),
            resources: BTreeMap::new(),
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

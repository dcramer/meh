#[cfg(test)]
mod tests;

use meh_link::{
    api::{
        Index, StartThread,
        activity::{Activity, GetActivity},
        notifications::NotificationPage,
        settings::ChangeSettings,
        threads::{
            ArchivedThreads, ListThreads, SearchThreads, SearchTitles, ThreadList, ThreadsFound,
        },
        usage::UsageKept,
    },
    legacy_chats::{Retarget, as_chat_in, as_project},
    search::Results,
    system_load::LoadReport,
};
use meh_proto::id::ChatId;
use std::{
    any::Any,
    collections::BTreeSet,
    sync::{Arc, PoisonError, RwLock},
};

#[derive(Clone, Default)]
pub(crate) struct ChatProtocol(Arc<RwLock<Gateway>>);

#[derive(Default)]
struct Gateway {
    knows_chats: bool,
    chats: BTreeSet<ChatId>,
}

impl ChatProtocol {
    pub fn update(&self, index: &Index, live: bool) {
        let mut gateway = self.0.write().unwrap_or_else(PoisonError::into_inner);
        gateway.knows_chats = live && index.knows_chats;
        gateway.chats = index.state.chat_ids();
    }

    pub fn knows_chats(&self) -> bool {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .knows_chats
    }

    pub fn request(&self, request: &mut dyn Any) {
        if self.knows_chats() {
            return;
        }
        if let Some(start) = request.downcast_mut::<StartThread>() {
            start.retarget(&as_project);
        } else if let Some(settings) = request.downcast_mut::<ChangeSettings>() {
            settings.chats_to_projects();
        } else if let Some(list) = request.downcast_mut::<ListThreads>() {
            list.retarget(&as_project);
        } else if let Some(search) = request.downcast_mut::<SearchThreads>() {
            search.retarget(&as_project);
        } else if let Some(titles) = request.downcast_mut::<SearchTitles>() {
            titles.retarget(&as_project);
        } else if let Some(activity) = request.downcast_mut::<GetActivity>() {
            activity.retarget(&as_project);
        }
    }

    pub fn reply<T: Any>(&self, mut answer: T) -> T {
        if let Some(index) = (&mut answer as &mut dyn Any).downcast_mut::<Index>() {
            index.projects_to_chats();
            self.update(index, true);
        } else {
            let gateway = self.0.read().unwrap_or_else(PoisonError::into_inner);
            normalize(&mut answer, &gateway.chats);
        }
        answer
    }
}

pub(crate) fn normalize(answer: &mut dyn Any, chats: &BTreeSet<ChatId>) {
    if chats.is_empty() {
        return;
    }
    let resolve = as_chat_in(chats);
    if let Some(found) = answer.downcast_mut::<ThreadsFound>() {
        found.threads.retarget(&resolve);
    } else if let Some(list) = answer.downcast_mut::<ThreadList>() {
        list.items.retarget(&resolve);
    } else if let Some(results) = answer.downcast_mut::<Results>() {
        results.retarget(&resolve);
    } else if let Some(archived) = answer.downcast_mut::<ArchivedThreads>() {
        archived.threads.retarget(&resolve);
    } else if let Some(load) = answer.downcast_mut::<LoadReport>() {
        load.not_on_the_list.retarget(&resolve);
    } else if let Some(page) = answer.downcast_mut::<NotificationPage>() {
        page.not_on_the_list.retarget(&resolve);
    } else if let Some(usage) = answer.downcast_mut::<UsageKept>() {
        usage.used.retarget(&resolve);
    } else if let Some(activity) = answer.downcast_mut::<Activity>() {
        activity.projects_to_chats(chats);
    }
}

pub(crate) fn normalize_kept(answer: &mut Arc<dyn Any + Send + Sync>, chats: &BTreeSet<ChatId>) {
    if let Some(its) = Arc::get_mut(answer) {
        normalize(its, chats);
        return;
    }
    fn updated<T: Clone + Any + Send + Sync>(
        answer: &dyn Any,
        chats: &BTreeSet<ChatId>,
    ) -> Option<Arc<dyn Any + Send + Sync>> {
        let mut its = answer.downcast_ref::<T>()?.clone();
        normalize(&mut its, chats);
        Some(Arc::new(its))
    }
    let its = answer.as_ref();
    let updated = updated::<LoadReport>(its, chats)
        .or_else(|| updated::<NotificationPage>(its, chats))
        .or_else(|| updated::<UsageKept>(its, chats))
        .or_else(|| updated::<Activity>(its, chats));
    if let Some(updated) = updated {
        *answer = updated;
    }
}

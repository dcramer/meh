mod listed_threads;
mod watched_threads;

use crate::now_ms;
pub(crate) use listed_threads::ListedThreads;
use meh_link::api::{DerivedStates, Index, Listed, News, Threads};
use meh_proto::{
    extension::API,
    id::{DeviceId, ThreadId},
};
use std::{collections::BTreeMap, ops::Deref};
use tokio::sync::{broadcast, watch};
use watched_threads::WatchedThreads;

const BROADCAST_CAPACITY: usize = 1024;

pub type ClientUpdate = (Option<DeviceId>, News);

pub struct Subscriptions {
    index: Index,
    updates: broadcast::Sender<ClientUpdate>,
    access_changed: watch::Sender<()>,
    listed: ListedThreads,
    watched: BTreeMap<DeviceId, WatchedThreads>,
}

impl Subscriptions {
    pub fn new(index: Index) -> Self {
        let (updates, _) = broadcast::channel(BROADCAST_CAPACITY);
        let states = Some(DerivedStates::said_by_the_gateway(&index, now_ms()));
        let mut index = Index {
            states,
            holds_messages: true,
            knows_extensions: API,
            knows_chats: true,
            ..index
        };
        index.sync_space_titles();
        Self {
            listed: ListedThreads::new(&index, now_ms()),
            index,
            updates,
            access_changed: watch::channel(()).0,
            watched: BTreeMap::new(),
        }
    }

    pub fn publish(&mut self, news: News) {
        self.publish_all(vec![news]);
    }

    pub fn publish_all(&mut self, news: Vec<News>) {
        let mut all = vec![];
        for mut news in news {
            if let News::Thread { thread, listed } = &mut news {
                self.asks_permission(*thread, listed);
            }
            let whose = self.whose_permission(&news);
            self.apply_and_broadcast(news.clone());
            let changed = whose.and_then(|thread| self.asks_now(thread));
            all.push(news);
            if let Some(changed) = changed {
                self.apply_and_broadcast(changed.clone());
                all.push(changed);
            }
        }
        let news = all;
        let states = self.index.states_after(&news, now_ms());
        states
            .into_iter()
            .for_each(|state| self.apply_and_broadcast(state));
    }

    fn whose_permission(&self, news: &News) -> Option<ThreadId> {
        let News::Permission {
            permission,
            request,
        } = news
        else {
            return None;
        };
        let request = request.as_deref();
        let its = request.or_else(|| self.index.permissions.get(permission))?;
        Some(its.thread)
    }

    fn asks_permission(&self, thread: ThreadId, listed: &mut Listed) {
        let open = self.index.open_permission(thread);
        if listed.permission.is_some() || open.is_some() {
            listed.asks_permission(open);
        }
    }

    fn asks_now(&self, thread: ThreadId) -> Option<News> {
        let was = self.index.threads.get(&thread)?;
        let mut listed = Box::new(was.clone());
        listed.asks_permission(self.index.open_permission(thread));
        (*listed != *was).then_some(News::Thread { thread, listed })
    }

    pub fn publish_due(&mut self, now_ms: u64) {
        let states = self.index.states_that_changed(now_ms);
        states
            .into_iter()
            .for_each(|state| self.apply_and_broadcast(state));
        let diff = self.listed.reconcile_listed(&self.index, now_ms);
        self.broadcast_list_diff(diff);
    }

    fn apply_and_broadcast(&mut self, news: News) {
        match news {
            News::Thread { thread, listed } => self.apply_thread_update(thread, Some(listed)),
            News::ThreadGone { thread } => self.apply_thread_update(thread, None),
            News::Notified { thread, .. } => {
                self.index.apply(news.clone());
                self.reconcile_listed([thread]);
                self.broadcast(news);
            }
            news => {
                let affects_access = matches!(news, News::State { .. } | News::All { .. });
                self.index.apply(news.clone());
                self.broadcast(news);
                if affects_access {
                    self.notify_access_changed();
                }
            }
        }
    }

    fn apply_thread_update(&mut self, thread: ThreadId, listed: Option<Box<Listed>>) {
        let previous = self.index.threads.get(&thread);
        let placement = |listed: &Listed| (listed.worker, listed.target);
        let moved = previous.map(placement) != listed.as_deref().map(placement);
        let affected = self
            .listed
            .update_thread(thread, previous, listed.as_deref());
        let was_listed = self.listed.contains(thread);
        self.index.apply(match listed {
            Some(listed) => News::Thread { thread, listed },
            None => News::ThreadGone { thread },
        });
        let listed = self.index.threads.get(&thread).cloned().map(Box::new);
        if moved {
            self.notify_access_changed();
        }
        let added = self.reconcile_listed(affected).contains(&thread);
        match listed {
            _ if added => {}
            Some(listed) if self.listed.contains(thread) => {
                self.broadcast(News::Thread { thread, listed });
            }
            None if was_listed => self.broadcast(News::ThreadGone { thread }),
            listed => self.notify_watchers(thread, listed),
        }
    }

    fn reconcile_listed(&mut self, affected: impl IntoIterator<Item = ThreadId>) -> Vec<ThreadId> {
        let diff = self.listed.reconcile(&self.index, affected, now_ms());
        let added = diff.added.clone();
        self.broadcast_list_diff(diff);
        added
    }

    fn broadcast_list_diff(&self, diff: listed_threads::ListDiff) {
        for thread in diff.added {
            let listed = Box::new(self.index.threads[&thread].clone());
            self.broadcast(News::Thread { thread, listed });
        }
        if !diff.removed.is_empty() {
            let threads = diff.removed;
            self.broadcast(News::LeftTheList { threads });
        }
    }

    fn notify_watchers(&mut self, thread: ThreadId, listed: Option<Box<Listed>>) {
        for (app, _) in self.watched.iter().filter(|(_, set)| set.contains(thread)) {
            let listed = listed.clone();
            self.send_to_client(*app, News::NotOnTheList { thread, listed });
        }
        if listed.is_none() {
            self.watched.values_mut().for_each(|set| set.remove(thread));
        }
    }

    fn broadcast(&self, news: News) {
        let _ = self.updates.send((None, news));
    }

    pub fn send_to_client(&self, client: DeviceId, news: News) {
        let _ = self.updates.send((Some(client), news));
    }

    pub fn subscribe_with_snapshot(&mut self) -> (Index, broadcast::Receiver<ClientUpdate>) {
        (self.client_index(), self.updates.subscribe())
    }

    pub fn notify_access_changed(&self) {
        self.access_changed.send_replace(());
    }

    pub fn subscribe_access_changes(&self) -> watch::Receiver<()> {
        self.access_changed.subscribe()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ClientUpdate> {
        self.updates.subscribe()
    }

    pub fn client_index(&mut self) -> Index {
        let all = std::mem::take(&mut self.index.threads);
        let mut index = self.index.clone();
        index.threads = self.listed.filter(&all);
        self.index.threads = all;
        index
    }

    pub fn is_listed(&self, thread: ThreadId) -> bool {
        self.listed.contains(thread)
    }

    pub fn watch_thread(&mut self, app: DeviceId, thread: ThreadId) -> Threads {
        let family = self.listed.family(&self.index.threads, thread);
        if self.index.apps.get(&app).is_some_and(|info| info.online) {
            let set = self.watched.entry(app).or_default();
            set.insert_all(&family);
        }
        let all = family.into_iter();
        all.map(|id| (id, self.index.threads[&id].clone()))
            .collect()
    }

    pub fn unwatch_app(&mut self, app: DeviceId) {
        self.watched.remove(&app);
    }

    pub fn index_mut(&mut self) -> &mut Index {
        &mut self.index
    }
}

impl Deref for Subscriptions {
    type Target = Index;

    fn deref(&self) -> &Index {
        &self.index
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{WorkerInfo, devices::DeviceIs, profiles::Room},
        shared::Profile,
        system_load::SystemLoad,
    };
    use meh_proto::{
        id::{ProfileId, SpaceId},
        profile::{Account, Harness},
        quota::Reading,
    };

    #[test]
    fn broadcast_updates_match_index_and_directed_updates_stay_unapplied() {
        let mut subscriptions = Subscriptions::new(Index::default());
        let (mut index, mut updates) = subscriptions.subscribe_with_snapshot();
        let (worker, client) = (DeviceId::made_at(1), DeviceId::made_at(2));
        let load = SystemLoad::default();
        subscriptions.publish(News::Load { worker, load });
        subscriptions.send_to_client(client, News::NotificationsSeen { at_ms: 7 });
        let (to, event) = updates.try_recv().unwrap();
        index.apply(event);
        assert_eq!((to, &index), (None, &*subscriptions));
        assert_eq!(subscriptions.loads.len(), 1);
        assert_eq!(updates.try_recv().unwrap().0, Some(client));
        assert_eq!(
            subscriptions.notifications.seen_ms, 0,
            "it's for one, not saved"
        );
    }

    fn drain_news(updates: &mut broadcast::Receiver<ClientUpdate>) -> Vec<News> {
        std::iter::from_fn(|| updates.try_recv().ok())
            .map(|(_, news)| news)
            .collect()
    }

    #[test]
    fn an_app_that_takes_titles_as_they_come_hears_the_spaces_name() {
        let (space, thread, device) = (
            SpaceId::made_at(1),
            ThreadId::made_at(2),
            DeviceId::made_at(3),
        );
        let its = serde_json::json!({
            "thread_id": thread, "owner_device_id": device, "name": "Lab",
        });
        let summary = Some(serde_json::from_value(its).unwrap());
        let listed = || {
            let summary = meh_testing::thread_summary("Home", ProfileId::made_at(1), now_ms());
            Box::new(Listed::new(device, space, summary))
        };
        let mut subscriptions = Subscriptions::new(Index::default());
        let mut updates = subscriptions.subscribe();
        subscriptions.publish(News::Space { space, summary });
        for _ in 0..2 {
            let listed = listed();
            subscriptions.publish(News::Thread { thread, listed });
        }
        let titles = drain_news(&mut updates)
            .into_iter()
            .filter_map(|news| match news {
                News::Thread { listed, .. } => Some(listed.summary.title),
                _ => None,
            });
        assert_eq!(titles.collect::<Vec<_>>(), ["Lab"; 2]);
    }

    #[test]
    fn device_state_broadcasts_only_on_change() {
        let worker = DeviceId::made_at(1);
        let mut subscriptions = Subscriptions::new(Index::default());
        let (mut index, mut updates) = subscriptions.subscribe_with_snapshot();
        let mut info = WorkerInfo {
            online: true,
            ..WorkerInfo::default()
        };
        let mut publish = |subscriptions: &mut Subscriptions, info: &WorkerInfo| {
            let info = Box::new(info.clone());
            subscriptions.publish(News::Worker { worker, info });
            let received = drain_news(&mut updates);
            received.iter().for_each(|news| index.apply(news.clone()));
            assert_eq!(index, **subscriptions);
            let states = received.into_iter().filter_map(|news| match news {
                News::DeviceIs { device, state } => Some((device, state?.is)),
                _ => None,
            });
            states.collect::<Vec<_>>()
        };
        assert_eq!(
            publish(&mut subscriptions, &info),
            [(worker, DeviceIs::Online)]
        );
        info.threads.disk_bytes = 7;
        assert_eq!(
            publish(&mut subscriptions, &info),
            [],
            "that says nothing about it"
        );
        (info.online, info.update.is_restarting) = (false, true);
        assert_eq!(
            publish(&mut subscriptions, &info),
            [(worker, DeviceIs::Restarting)]
        );
        info.update.is_restarting = false;
        assert_eq!(
            publish(&mut subscriptions, &info),
            [(worker, DeviceIs::Offline)]
        );
    }

    #[test]
    fn exhausted_quota_clears_when_reset_time_elapses() {
        let (now, profile) = (now_ms(), ProfileId::made_at(1));
        let mut index = Index::default();
        let account = Account::Subscription {
            email: None,
            plan: None,
            organization: None,
        };
        let entry = Profile {
            name: "Claude".into(),
            harness: Harness::ClaudeCode,
            account,
            group: None,
        };
        index.state.profiles.insert(profile, entry);
        let mut subscriptions = Subscriptions::new(index);
        let until_ms = now + 60_000;
        let readings = vec![Reading {
            limit: "all".into(),
            name: None,
            window: "5-hour".into(),
            used_percent: 100.,
            resets_at_ms: Some(until_ms),
            as_of_ms: now,
        }];
        subscriptions.publish(News::Quota { profile, readings });
        let room = |subscriptions: &Subscriptions| subscriptions.profile(profile, now).room.clone();
        assert_eq!(room(&subscriptions), Room::Out { until_ms });
        let (_, mut updates) = subscriptions.subscribe_with_snapshot();
        subscriptions.publish_due(until_ms - 1);
        assert_eq!(drain_news(&mut updates), []);
        subscriptions.publish_due(until_ms);
        assert_eq!(drain_news(&mut updates).len(), 1);
        assert_eq!(room(&subscriptions), Room::Unknown);
    }
}

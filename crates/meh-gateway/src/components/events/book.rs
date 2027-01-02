use jiff::Timestamp;
use meh_daemon_common::mcp::events::{EventOccurrence, PollResult};
use meh_link::{
    api::events::{EventOutcome, ReceivedEvent, TakenOutcome},
    shared::ToolOwner,
};
use meh_proto::{
    artifact::truncate_utf8_bytes,
    id::{AutomationId, EventSubscriptionId, ThreadId, WaitId},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const SECOND_MS: u64 = 1000;
const MINUTE_MS: u64 = 60 * SECOND_MS;
const HOUR_MS: u64 = 60 * MINUTE_MS;
const SHORTEST_INTERVAL_MS: u64 = 30 * SECOND_MS;
const LONGEST_INTERVAL_MS: u64 = HOUR_MS;
const LONGEST_BACKOFF_MS: u64 = 10 * MINUTE_MS;
const LONGEST_RETRY_AFTER_MS: u64 = HOUR_MS;
const NEXT_PAGE_MS: u64 = SECOND_MS;
const CLOCKS_DIFFER_MS: u64 = MINUTE_MS;
const LATE_AFTER_MS: u64 = 2 * MINUTE_MS;
const GRACE_MS: u64 = 2 * MINUTE_MS;
const UNUSED_FOR_MS: u64 = HOUR_MS;
const UNDELIVERED_FOR_MS: u64 = 24 * HOUR_MS;
const LONGEST_WAIT_MS: u64 = 25 * HOUR_MS;
const MOST_RECENT: usize = 1000;
const MOST_ACTIVE: usize = 50;
const LARGEST_EVENT: usize = 16 * 1024;
const LARGEST_OUTCOME: usize = 36 * 1024;
const LARGEST_CURSOR: usize = 8 * 1024;
const LONGEST_ID: usize = 256;
const LONGEST_TIMESTAMP: usize = 64;
const MOST_PAGES: u32 = 10;
pub const MOST_EVENTS: u32 = 100;

#[derive(Clone, Debug, PartialEq)]
pub struct Subscription {
    pub owner: ToolOwner,
    pub name: String,
    pub arguments: Value,
    pub progress: Progress,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Progress {
    pub account: String,
    pub cursor: Option<String>,
    pub polled_ms: Option<u64>,
    pub expected_ms: u64,
    pub next_ms: u64,
    pub failures: u32,
    pub was_not_found: bool,
    pub pages: u32,
    pub recent: VecDeque<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EventWait {
    pub id: WaitId,
    pub asked_ms: u64,
    pub until_ms: u64,
    #[serde(default)]
    pub was_shown: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Membership {
    pub joined_ms: u64,
    pub has_caught_up: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Listener {
    #[serde(flatten)]
    pub membership: Membership,
    pub waits: Vec<EventWait>,
    pub over_ms: Option<u64>,
    pub outcome: EventOutcome,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Book {
    pub subscriptions: BTreeMap<EventSubscriptionId, Subscription>,
    pub listeners: BTreeMap<(EventSubscriptionId, ThreadId), Listener>,
    pub automations: BTreeMap<AutomationId, (EventSubscriptionId, Membership)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Subscribed {
    pub owner: ToolOwner,
    pub name: String,
    pub arguments: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Poll {
    pub owner: ToolOwner,
    pub name: String,
    pub arguments: Value,
    pub account: String,
    pub cursor: Option<String>,
    pub has_dropped_cursor: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arrived {
    pub account: String,
    pub sent_cursor: bool,
    pub has_dropped_cursor: bool,
    pub page: PollResult,
}

impl EventWait {
    fn orphaned_ms(&self, online_ms: Option<u64>) -> Option<u64> {
        let online_ms = online_ms.filter(|_| !self.was_shown)?;
        Some(self.asked_ms.max(online_ms) + GRACE_MS)
    }
}

struct News {
    events: Vec<(Option<u64>, ReceivedEvent)>,
    unread: u64,
    missed_since_ms: Option<u64>,
    is_first: bool,
    has_more: bool,
}

impl Membership {
    fn joins_at(now_ms: u64) -> Self {
        Self {
            joined_ms: now_ms,
            has_caught_up: false,
        }
    }

    fn was_listening(&self, now_ms: u64) -> bool {
        self.has_caught_up || now_ms > self.joined_ms + LATE_AFTER_MS
    }

    fn wants(&self, occurred_ms: Option<u64>) -> bool {
        self.has_caught_up || occurred_ms.is_none_or(|at| at + CLOCKS_DIFFER_MS >= self.joined_ms)
    }

    fn receives(
        &mut self,
        news: &News,
        outcome: &mut EventOutcome,
        now_ms: u64,
        has_room: impl Fn(&EventOutcome, &ReceivedEvent) -> bool,
    ) {
        let is_first = news.is_first && !self.has_caught_up;
        let missed_since_ms = news.missed_since_ms.or(is_first.then_some(self.joined_ms));
        if let Some(since_ms) = missed_since_ms.filter(|_| self.was_listening(now_ms)) {
            let since_ms = since_ms.max(self.joined_ms);
            let missed = &mut outcome.missed_since_ms;
            *missed = Some(missed.map_or(since_ms, |its| its.min(since_ms)));
        }
        for (occurred_ms, event) in &news.events {
            if !self.wants(*occurred_ms) {
                continue;
            }
            match has_room(outcome, event) {
                true => outcome.events.push(event.clone()),
                false => outcome.omitted += 1,
            }
        }
        outcome.omitted += news.unread;
        self.has_caught_up |= !news.has_more;
    }
}

impl Listener {
    fn drop_waits(&mut self, now_ms: u64, is_over: impl Fn(&EventWait) -> bool) {
        let before = self.waits.len();
        self.waits.retain(|wait| !is_over(wait));
        if self.waits.len() < before && self.waits.is_empty() {
            self.over_ms = Some(now_ms);
        }
    }

    fn is_waiting(&self, now_ms: u64) -> bool {
        let mut waits = self.waits.iter();
        self.outcome.is_empty() && waits.any(|wait| now_ms < wait.until_ms + GRACE_MS)
    }

    fn forgotten_ms(&self) -> u64 {
        match self.waits.iter().map(|wait| wait.until_ms).max() {
            Some(until_ms) => until_ms + UNDELIVERED_FOR_MS,
            None => self.over_ms.unwrap_or(self.membership.joined_ms) + UNUSED_FOR_MS,
        }
    }
}

fn fits_a_wait(outcome: &EventOutcome, event: &ReceivedEvent) -> bool {
    let size = |its: &ReceivedEvent| its.id.len() + its.timestamp.len() + its.data.len();
    outcome.events.iter().map(size).sum::<usize>() + size(event) <= LARGEST_OUTCOME
}

fn received(event: EventOccurrence) -> (Option<u64>, ReceivedEvent) {
    let occurred: Option<Timestamp> = event.timestamp.parse().ok();
    let occurred_ms = occurred.and_then(|at| u64::try_from(at.as_millisecond()).ok());
    let data = event.data.to_string();
    let kept = truncate_utf8_bytes(&data, LARGEST_EVENT);
    let received = ReceivedEvent {
        id: truncate_utf8_bytes(&event.event_id, LONGEST_ID).to_owned(),
        timestamp: truncate_utf8_bytes(&event.timestamp, LONGEST_TIMESTAMP).to_owned(),
        is_truncated: kept.len() < data.len(),
        data: kept.to_owned(),
    };
    (occurred_ms, received)
}

impl Book {
    pub fn find(&self, asked: &Subscribed) -> Option<EventSubscriptionId> {
        let mut all = self.subscriptions.iter();
        let found = all.find(|(_, its)| {
            its.owner == asked.owner && its.name == asked.name && its.arguments == asked.arguments
        });
        found.map(|(id, _)| *id)
    }

    pub fn with_wait(&self, thread: ThreadId, wait: WaitId) -> Option<EventSubscriptionId> {
        let mut all = self.listeners.iter();
        let found = all.find(|((_, its), listener)| {
            *its == thread && listener.waits.iter().any(|it| it.id == wait)
        });
        found.map(|((id, _), _)| *id)
    }

    fn of_thread(&self, thread: ThreadId) -> impl Iterator<Item = &Listener> {
        let all = self.listeners.iter();
        let its = all.filter(move |((_, its), _)| *its == thread);
        its.map(|(_, listener)| listener)
    }

    fn of_thread_mut(&mut self, thread: ThreadId) -> impl Iterator<Item = &mut Listener> {
        let all = self.listeners.iter_mut();
        let its = all.filter(move |((_, its), _)| *its == thread);
        its.map(|(_, listener)| listener)
    }

    pub fn orphaned_ms(&self, thread: ThreadId, online_ms: Option<u64>) -> Option<u64> {
        let waits = self.of_thread(thread).flat_map(|its| &its.waits);
        waits.filter_map(|wait| wait.orphaned_ms(online_ms)).min()
    }

    pub fn drop_orphans(&mut self, thread: ThreadId, online_ms: Option<u64>, now_ms: u64) {
        for listener in self.of_thread_mut(thread) {
            listener.drop_waits(now_ms, |wait| {
                wait.orphaned_ms(online_ms).is_some_and(|at| now_ms >= at)
            });
        }
    }

    pub fn show(&mut self, thread: ThreadId, shown: &BTreeSet<WaitId>, now_ms: u64) {
        for listener in self.of_thread_mut(thread) {
            if listener.outcome.is_empty() {
                listener.drop_waits(now_ms, |wait| wait.was_shown && !shown.contains(&wait.id));
            }
            for wait in &mut listener.waits {
                wait.was_shown |= shown.contains(&wait.id);
            }
        }
    }

    pub fn undelivered(
        &self,
        thread: ThreadId,
        sent: &BTreeSet<WaitId>,
    ) -> Option<(WaitId, EventOutcome)> {
        let all = self.of_thread(thread).filter(|its| !its.outcome.is_empty());
        let mut waits = all.flat_map(|its| its.waits.iter().map(|wait| (wait, &its.outcome)));
        let found = waits.find(|(wait, _)| wait.was_shown && !sent.contains(&wait.id));
        found.map(|(wait, outcome)| (wait.id, outcome.clone()))
    }

    pub fn settle(
        &mut self,
        thread: ThreadId,
        wait: WaitId,
        taken: Option<&TakenOutcome>,
        now_ms: u64,
    ) {
        for listener in self.of_thread_mut(thread) {
            if listener.waits.iter().all(|its| its.id != wait) {
                continue;
            }
            if let Some(taken) = taken {
                listener.outcome.remove(taken);
            }
            listener.drop_waits(now_ms, |its| its.id == wait);
        }
    }

    pub fn has_thread(&self, thread: ThreadId) -> bool {
        self.listeners.keys().any(|(_, its)| *its == thread)
    }

    fn listeners_of(&self, id: EventSubscriptionId) -> impl Iterator<Item = (ThreadId, &Listener)> {
        let all = self.listeners.iter();
        let its = all.filter(move |((subscription, _), _)| *subscription == id);
        its.map(|((_, thread), listener)| (*thread, listener))
    }

    fn listeners_of_mut(
        &mut self,
        id: EventSubscriptionId,
    ) -> impl Iterator<Item = (ThreadId, &mut Listener)> {
        let all = self.listeners.iter_mut();
        let its = all.filter(move |((subscription, _), _)| *subscription == id);
        its.map(|((_, thread), listener)| (*thread, listener))
    }

    pub fn automations_of(&self, id: EventSubscriptionId) -> impl Iterator<Item = AutomationId> {
        let all = self.automations.iter();
        let its = all.filter(move |(_, (subscription, _))| *subscription == id);
        its.map(|(automation, _)| *automation)
    }

    pub fn is_active(&self, id: EventSubscriptionId, now_ms: u64) -> bool {
        self.listeners_of(id).any(|(_, its)| its.is_waiting(now_ms))
            || self.automations_of(id).next().is_some()
    }

    pub fn is_full(&self, now_ms: u64) -> bool {
        let all = self.subscriptions.keys();
        all.filter(|id| self.is_active(**id, now_ms)).count() >= MOST_ACTIVE
    }

    pub fn has_waiting(
        &self,
        id: EventSubscriptionId,
        now_ms: u64,
        is_it: impl Fn(ThreadId) -> bool,
    ) -> bool {
        self.listeners_of(id)
            .any(|(thread, its)| its.is_waiting(now_ms) && is_it(thread))
    }

    pub fn due_ms(&self, id: EventSubscriptionId, now_ms: u64) -> Option<u64> {
        let its = self.subscriptions.get(&id)?;
        if self.is_active(id, now_ms) {
            return Some(its.progress.next_ms);
        }
        let all = self.listeners_of(id);
        all.map(|(_, its)| its.forgotten_ms()).min()
    }

    fn open(&mut self, asked: Subscribed, now_ms: u64) -> EventSubscriptionId {
        let id = self.find(&asked).unwrap_or_else(|| {
            let id = EventSubscriptionId::made_at(now_ms);
            let subscription = Subscription {
                owner: asked.owner,
                name: asked.name,
                arguments: asked.arguments,
                progress: Progress::default(),
            };
            self.subscriptions.insert(id, subscription);
            id
        });
        let was_active = self.is_active(id, now_ms);
        let progress = &mut self
            .subscriptions
            .get_mut(&id)
            .expect("it's there")
            .progress;
        if !was_active && progress.cursor.is_none() {
            progress.polled_ms = progress.polled_ms.map(|_| now_ms);
            progress.expected_ms = now_ms;
        }
        id
    }

    pub fn join(&mut self, asked: Subscribed, automation: AutomationId, now_ms: u64) {
        let id = self.open(asked, now_ms);
        let joined = self.automations.get(&automation);
        if joined.is_none_or(|(its, _)| *its != id) {
            let membership = Membership::joins_at(now_ms);
            self.automations.insert(automation, (id, membership));
        }
    }

    pub fn leave(&mut self, automation: AutomationId) -> Option<Subscribed> {
        let (id, _) = self.automations.remove(&automation)?;
        let its = self.subscriptions.get(&id)?;
        Some(Subscribed {
            owner: its.owner,
            name: its.name.clone(),
            arguments: its.arguments.clone(),
        })
    }

    pub fn subscribe(
        &mut self,
        asked: Subscribed,
        thread: ThreadId,
        wait: EventWait,
        now_ms: u64,
    ) -> EventSubscriptionId {
        let id = self.open(asked, now_ms);
        let listener = self.listeners.entry((id, thread)).or_default();
        if listener.membership.joined_ms == 0 || listener.outcome.ended.take().is_some() {
            listener.membership = Membership::joins_at(now_ms);
        }
        listener.over_ms = None;
        if listener.waits.iter().all(|its| its.id != wait.id) {
            listener.waits.push(EventWait {
                until_ms: wait.until_ms.min(now_ms + LONGEST_WAIT_MS),
                ..wait
            });
        }
        id
    }

    pub fn poll(&self, id: EventSubscriptionId, account: String) -> Option<Poll> {
        let its = self.subscriptions.get(&id)?;
        let cursor = its.progress.cursor.clone();
        let is_another = its.progress.polled_ms.is_some() && its.progress.account != account;
        Some(Poll {
            owner: its.owner,
            name: its.name.clone(),
            arguments: its.arguments.clone(),
            has_dropped_cursor: is_another,
            cursor: cursor.filter(|_| !is_another),
            account,
        })
    }

    pub fn receive(
        &mut self,
        id: EventSubscriptionId,
        arrived: Arrived,
        now_ms: u64,
        has_access: impl Fn(ThreadId) -> bool,
    ) -> Vec<(AutomationId, EventOutcome)> {
        let Some(subscription) = self.subscriptions.get_mut(&id) else {
            return vec![];
        };
        let (progress, page) = (&mut subscription.progress, arrived.page);
        let is_late = !arrived.sent_cursor && now_ms > progress.expected_ms + LATE_AFTER_MS;
        let may_have_missed =
            arrived.has_dropped_cursor || is_late || page.truncated && arrived.sent_cursor;
        let missed_since_ms = progress.polled_ms.filter(|_| may_have_missed);
        let is_first = progress.polled_ms.is_none() && !arrived.sent_cursor;
        let most = MOST_EVENTS as usize;
        let unread = page.events.len().saturating_sub(most) as u64;
        let mut new = vec![];
        for event in page.events.into_iter().take(most) {
            let (occurred_ms, event) = received(event);
            if !progress.recent.contains(&event.id) {
                progress.recent.push_back(event.id.clone());
                new.push((occurred_ms, event));
            }
        }
        let cursor = page.cursor.filter(|its| its.len() <= LARGEST_CURSOR);
        let extra = progress.recent.len().saturating_sub(MOST_RECENT);
        progress.recent.drain(..extra);
        let has_moved = !new.is_empty() || progress.cursor != cursor;
        let has_more = page.has_more && has_moved && cursor.is_some();
        let pages = match has_more && progress.pages + 1 < MOST_PAGES {
            true => progress.pages + 1,
            false => 0,
        };
        let interval_ms = match pages {
            1.. => NEXT_PAGE_MS,
            0 => page
                .next_poll_ms
                .unwrap_or_default()
                .clamp(SHORTEST_INTERVAL_MS, LONGEST_INTERVAL_MS),
        };
        *progress = Progress {
            account: arrived.account,
            cursor,
            pages,
            polled_ms: Some(now_ms),
            expected_ms: now_ms + interval_ms,
            next_ms: now_ms + interval_ms,
            failures: 0,
            was_not_found: false,
            recent: std::mem::take(&mut progress.recent),
        };
        let news = News {
            events: new,
            unread,
            missed_since_ms,
            is_first,
            has_more,
        };
        for (thread, listener) in self.listeners_of_mut(id) {
            if has_access(thread) {
                let Listener {
                    membership,
                    outcome,
                    ..
                } = listener;
                membership.receives(&news, outcome, now_ms, fits_a_wait);
            }
        }
        let mut received = vec![];
        for (automation, (subscription, membership)) in &mut self.automations {
            if *subscription == id {
                let mut outcome = EventOutcome::default();
                membership.receives(&news, &mut outcome, now_ms, |_, _| true);
                received.push((*automation, outcome));
            }
        }
        received.retain(|(_, outcome)| !outcome.is_empty());
        received
    }

    pub fn fail(&mut self, id: EventSubscriptionId, retry_after_ms: Option<u64>, now_ms: u64) {
        let Some(subscription) = self.subscriptions.get_mut(&id) else {
            return;
        };
        let progress = &mut subscription.progress;
        let times = 2_u64.saturating_pow(progress.failures);
        let backoff_ms = SHORTEST_INTERVAL_MS
            .saturating_mul(times)
            .min(LONGEST_BACKOFF_MS);
        let asked_ms = retry_after_ms.unwrap_or_default();
        let wait_ms = backoff_ms.max(asked_ms.min(LONGEST_RETRY_AFTER_MS));
        progress.failures = progress.failures.saturating_add(1);
        progress.next_ms = now_ms + wait_ms;
    }

    pub fn fail_as_not_found(&mut self, id: EventSubscriptionId, now_ms: u64) -> bool {
        self.fail(id, None, now_ms);
        let subscription = self.subscriptions.get_mut(&id);
        subscription.is_some_and(|its| std::mem::replace(&mut its.progress.was_not_found, true))
    }

    pub fn end(&mut self, id: EventSubscriptionId, why: &str, is_over: impl Fn(ThreadId) -> bool) {
        for (thread, listener) in self.listeners_of_mut(id) {
            if is_over(thread) && listener.outcome.ended.is_none() {
                listener.outcome.ended = Some(why.to_owned());
            }
        }
    }

    pub fn forget_thread(&mut self, thread: ThreadId) {
        self.listeners.retain(|(_, its), _| *its != thread);
    }

    pub fn forget_unused(&mut self, now_ms: u64) {
        self.listeners.retain(|_, its| {
            let is_told = its.waits.is_empty() && its.outcome.says_only_that_it_ended();
            !is_told && now_ms < its.forgotten_ms()
        });
        let threads = self.listeners.keys().map(|(id, _)| *id);
        let automations = self.automations.values().map(|(id, _)| *id);
        let used: BTreeSet<_> = threads.chain(automations).collect();
        self.subscriptions.retain(|id, _| used.contains(id));
    }
}

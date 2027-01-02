use super::EndedWebhook;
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
pub const LEASE_MS: u64 = HOUR_MS;
const NEXT_PAGE_MS: u64 = SECOND_MS;
const CLOCKS_DIFFER_MS: u64 = MINUTE_MS;
const LATE_AFTER_MS: u64 = 2 * MINUTE_MS;
const GRACE_MS: u64 = 2 * MINUTE_MS;
const UNUSED_FOR_MS: u64 = HOUR_MS;
const UNDELIVERED_FOR_MS: u64 = 24 * HOUR_MS;
const LONGEST_WAIT_MS: u64 = 25 * HOUR_MS;
const MOST_RECENT: usize = 1000;
const MOST_ACTIVE: usize = 50;
const USUAL_AUTOMATIC_INTERVAL_MS: u64 = MINUTE_MS;
pub const MOST_AUTOMATIC: usize = 500;
const WITHDRAWN: &str = "the extension is off";
const LARGEST_EVENT: usize = 16 * 1024;
const LARGEST_OUTCOME: usize = 36 * 1024;
const LARGEST_CURSOR: usize = 8 * 1024;
const LONGEST_ID: usize = 256;
const LONGEST_TIMESTAMP: usize = 64;
const MOST_PAGES: u32 = 10;
const MOST_FIRST_REFUSALS: u32 = 5;
pub const MOST_EVENTS: u32 = 100;

#[derive(Clone, Debug, PartialEq)]
pub struct Subscription {
    pub owner: ToolOwner,
    pub thread: Option<ThreadId>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webhook: Option<Webhook>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Webhook {
    pub url: Option<String>,
    pub expires_ms: Option<u64>,
    pub is_to_replay: bool,
    pub missed_since_ms: Option<u64>,
    pub failing_since_ms: Option<u64>,
    pub leased_cursor: Option<String>,
    pub was_accepted: bool,
    pub refusals: u32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub was_unavailable: bool,
    pub messages: VecDeque<String>,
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
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_automatic: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub was_told: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_withdrawn: bool,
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
    pub thread: Option<ThreadId>,
    pub name: String,
    pub arguments: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Poll {
    pub owner: ToolOwner,
    pub thread: Option<ThreadId>,
    pub name: String,
    pub arguments: Value,
    pub account: String,
    pub cursor: Option<String>,
    pub has_dropped_cursor: bool,
    pub ends_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Leased {
    pub url: String,
    pub expires_ms: Option<u64>,
    pub failing_since_ms: Option<u64>,
    pub couldnt_replay: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WebhookNews {
    pub message: String,
    pub event: Option<EventOccurrence>,
    pub cursor: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arrived {
    pub account: String,
    pub sent_cursor: bool,
    pub has_dropped_cursor: bool,
    pub page: PollResult,
    pub lease: Option<Leased>,
}

impl Poll {
    pub fn asked(&self) -> Subscribed {
        Subscribed {
            owner: self.owner,
            thread: self.thread,
            name: self.name.clone(),
            arguments: self.arguments.clone(),
        }
    }
}

impl Subscription {
    pub fn asked(&self) -> Subscribed {
        Subscribed {
            owner: self.owner,
            thread: self.thread,
            name: self.name.clone(),
            arguments: self.arguments.clone(),
        }
    }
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
    is_gap: bool,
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
        let is_told = news.is_gap || self.was_listening(now_ms);
        if let Some(since_ms) = missed_since_ms.filter(|_| is_told) {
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
            if self.is_automatic {
                self.outcome.ended = None;
            }
        }
    }

    fn has_events(&self) -> bool {
        !self.outcome.events.is_empty() || self.outcome.omitted > 0
    }

    fn listens_automatically(&self) -> bool {
        self.is_automatic && !self.has_events() && self.outcome.ended.is_none()
    }

    fn is_listening(&self, now_ms: u64) -> bool {
        self.listens_automatically() || self.is_waiting(now_ms)
    }

    fn is_waiting(&self, now_ms: u64) -> bool {
        let mut waits = self.waits.iter();
        self.outcome.is_empty() && waits.any(|wait| now_ms < wait.until_ms + GRACE_MS)
    }

    fn forgotten_ms(&self) -> Option<u64> {
        match self.waits.iter().map(|wait| wait.until_ms).max() {
            Some(until_ms) => Some(until_ms + UNDELIVERED_FOR_MS),
            None if self.is_automatic || self.is_withdrawn => None,
            None => Some(self.over_ms.unwrap_or(self.membership.joined_ms) + UNUSED_FOR_MS),
        }
    }
}

fn fits_a_wait(outcome: &EventOutcome, event: &ReceivedEvent) -> bool {
    let size = |its: &ReceivedEvent| its.id.len() + its.timestamp.len() + its.data.len();
    outcome.events.iter().map(size).sum::<usize>() + size(event) <= LARGEST_OUTCOME
}

fn keep_newest(all: &mut VecDeque<String>) {
    let extra = all.len().saturating_sub(MOST_RECENT);
    all.drain(..extra);
}

impl Webhook {
    fn new_failure_ms(&self, lease: &Leased) -> Option<u64> {
        let failing_ms = lease.failing_since_ms;
        failing_ms.filter(|_| failing_ms != self.failing_since_ms)
    }
}

impl Progress {
    fn take_new(
        &mut self,
        events: impl IntoIterator<Item = EventOccurrence>,
    ) -> Vec<(Option<u64>, ReceivedEvent)> {
        let mut new = vec![];
        for event in events {
            let (occurred_ms, event) = received(event);
            if !self.recent.contains(&event.id) {
                self.recent.push_back(event.id.clone());
                new.push((occurred_ms, event));
            }
        }
        keep_newest(&mut self.recent);
        new
    }

    fn missed_since_ms(&self, arrived: &Arrived, now_ms: u64) -> Option<u64> {
        let is_truncated = arrived.page.truncated && arrived.sent_cursor;
        if arrived.has_dropped_cursor || is_truncated {
            return self.polled_ms;
        }
        let Some(lease) = &arrived.lease else {
            let is_late = now_ms > self.expected_ms + LATE_AFTER_MS && !arrived.sent_cursor;
            return self.polled_ms.filter(|_| is_late);
        };
        let webhook = self.webhook.as_ref()?;
        if arrived.sent_cursor {
            let since_ms = webhook.missed_since_ms.or(self.polled_ms);
            return since_ms.filter(|_| lease.couldnt_replay);
        }
        let lapsed_ms = webhook.expires_ms.filter(|at| now_ms > *at);
        let all = [
            webhook.missed_since_ms,
            lapsed_ms,
            webhook.new_failure_ms(lease),
        ];
        all.into_iter().flatten().min()
    }

    fn leased(&self, lease: Leased, sent_cursor: bool, now_ms: u64) -> (Webhook, u64) {
        let before = self.webhook.clone().unwrap_or_default();
        let has_failed = before.new_failure_ms(&lease).is_some();
        let is_to_replay = sent_cursor && !before.is_to_replay && has_failed;
        let left_ms = lease
            .expires_ms
            .map_or(LEASE_MS, |at| at.saturating_sub(now_ms));
        let renews_in_ms = match is_to_replay || lease.couldnt_replay {
            true => SHORTEST_INTERVAL_MS,
            false => (left_ms / 2).clamp(SHORTEST_INTERVAL_MS, LEASE_MS / 2),
        };
        let webhook = Webhook {
            url: Some(lease.url),
            expires_ms: lease.expires_ms,
            is_to_replay,
            missed_since_ms: None,
            failing_since_ms: lease.failing_since_ms,
            leased_cursor: before.leased_cursor,
            was_accepted: true,
            refusals: 0,
            was_unavailable: false,
            messages: before.messages,
        };
        (webhook, renews_in_ms)
    }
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
            its.owner == asked.owner
                && its.thread == asked.thread
                && its.name == asked.name
                && its.arguments == asked.arguments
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

    pub fn undelivered_automatic(
        &self,
        thread: ThreadId,
        sent: &BTreeSet<EventSubscriptionId>,
    ) -> Option<(EventSubscriptionId, EventOutcome)> {
        let mut all = self.listeners.iter();
        let found = all.find(|((id, its), listener)| {
            let has_news = listener.is_withdrawn || listener.is_automatic && listener.has_events();
            *its == thread && listener.waits.is_empty() && has_news && !sent.contains(id)
        });
        found.map(|((id, _), listener)| match listener.is_withdrawn {
            true => {
                let ended = Some(WITHDRAWN.to_owned());
                let outcome = EventOutcome {
                    ended,
                    ..EventOutcome::default()
                };
                (*id, outcome)
            }
            false => (*id, listener.outcome.clone()),
        })
    }

    pub fn tells(&mut self, thread: ThreadId, id: EventSubscriptionId) {
        if let Some(listener) = self.listeners.get_mut(&(id, thread)) {
            listener.was_told = true;
        }
    }

    pub fn settle_automatic(
        &mut self,
        thread: ThreadId,
        id: EventSubscriptionId,
        was_withdrawn: bool,
        taken: Option<&TakenOutcome>,
    ) {
        if let Some(listener) = self.listeners.get_mut(&(id, thread)) {
            if was_withdrawn {
                (listener.is_withdrawn, listener.was_told) = (false, false);
                return;
            }
            match taken {
                Some(taken) => listener.outcome.remove(taken),
                None => listener.outcome = EventOutcome::default(),
            }
        }
    }

    pub fn withdrawn_threads(&self) -> BTreeSet<ThreadId> {
        let all = self.listeners.iter().filter(|(_, its)| its.is_withdrawn);
        all.map(|((_, thread), _)| *thread).collect()
    }

    pub fn undelivered_threads(&self) -> BTreeSet<ThreadId> {
        let all = self.listeners.iter();
        let its = all.filter(|(_, its)| its.is_automatic && its.has_events());
        its.map(|((_, thread), _)| *thread).collect()
    }

    pub fn overdue_automatic(
        &self,
        now_ms: u64,
        may_poll: impl Fn(EventSubscriptionId, ToolOwner) -> bool,
    ) -> Option<EventSubscriptionId> {
        let all = self.listeners.iter();
        let automatic = all.filter(|(_, its)| its.waits.is_empty() && its.listens_automatically());
        let subscriptions = automatic.filter_map(|((id, _), _)| {
            let its = self.subscriptions.get(id)?;
            let is_due = its.progress.next_ms <= now_ms && may_poll(*id, its.owner);
            is_due.then_some((its.progress.next_ms, *id))
        });
        subscriptions.min().map(|(_, id)| id)
    }

    pub fn is_unchanged_since(&self, id: EventSubscriptionId, poll: &Poll) -> bool {
        let its = self.subscriptions.get(&id);
        its.is_some_and(|its| match poll.has_dropped_cursor {
            true => its.progress.account != poll.account,
            false => its.progress.cursor == poll.cursor,
        })
    }

    pub fn has_failed(&self, id: EventSubscriptionId) -> bool {
        let its = self.subscriptions.get(&id);
        its.is_some_and(|its| {
            let webhook = its.progress.webhook.as_ref();
            its.progress.failures > 0 || webhook.is_some_and(|its| its.was_unavailable)
        })
    }

    pub fn has_thread(&self, thread: ThreadId) -> bool {
        self.listeners.keys().any(|(_, its)| *its == thread)
    }

    pub fn has_waits(&self, thread: ThreadId) -> bool {
        self.of_thread(thread).any(|its| !its.waits.is_empty())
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
        self.listeners_of(id)
            .any(|(_, its)| its.is_listening(now_ms))
            || self.automations_of(id).next().is_some()
    }

    pub fn is_requested(&self, id: EventSubscriptionId, now_ms: u64) -> bool {
        self.has_waiting(id, now_ms, |_| true) || self.automations_of(id).next().is_some()
    }

    pub fn is_automatic(&self, id: EventSubscriptionId) -> bool {
        self.listeners_of(id).any(|(_, its)| its.is_automatic)
    }

    pub fn is_full(&self, now_ms: u64) -> bool {
        let all = self.subscriptions.keys();
        all.filter(|id| self.is_requested(**id, now_ms)).count() >= MOST_ACTIVE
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
        all.filter_map(|(_, its)| its.forgotten_ms()).min()
    }

    fn open(&mut self, asked: Subscribed, now_ms: u64) -> EventSubscriptionId {
        let id = self.find(&asked).unwrap_or_else(|| {
            let id = EventSubscriptionId::made_at(now_ms);
            let subscription = Subscription {
                owner: asked.owner,
                thread: asked.thread,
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
            if let Some(webhook) = &mut progress.webhook {
                webhook.missed_since_ms = None;
                webhook.expires_ms = webhook.expires_ms.filter(|at| *at > now_ms);
            }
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
        self.subscriptions.get(&id).map(Subscription::asked)
    }

    pub fn listen(&mut self, asked: Subscribed, thread: ThreadId, now_ms: u64) {
        let known = self.find(&asked).map(|id| (id, thread));
        let listener = known.and_then(|known| self.listeners.get(&known));
        if listener.is_some_and(|its| its.is_automatic) {
            return;
        }
        let id = self.open(asked, now_ms);
        let listener = self.listeners.entry((id, thread)).or_default();
        listener.is_automatic = true;
        if listener.waits.is_empty() {
            listener.membership = Membership::joins_at(now_ms);
            listener.outcome = EventOutcome::default();
        }
    }

    pub fn stop_listening(
        &mut self,
        thread: ThreadId,
        goes_on: impl Fn(&Subscribed) -> bool,
        withdraws: impl Fn(ToolOwner) -> bool,
    ) {
        let subscriptions = &self.subscriptions;
        self.listeners.retain(|(id, its), listener| {
            if *its != thread || !listener.is_automatic {
                return true;
            }
            let Some(its) = subscriptions.get(id) else {
                return false;
            };
            if goes_on(&its.asked()) {
                return true;
            }
            listener.is_automatic = false;
            listener.is_withdrawn |= listener.was_told && withdraws(its.owner);
            if listener.waits.is_empty() {
                listener.membership = Membership::default();
                listener.outcome = EventOutcome::default();
            }
            listener.is_withdrawn || !listener.waits.is_empty()
        });
    }

    pub fn automatic_threads(&self) -> BTreeSet<ThreadId> {
        let all = self.listeners.iter().filter(|(_, its)| its.is_automatic);
        all.map(|((_, thread), _)| *thread).collect()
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
        if listener.is_automatic && listener.waits.is_empty() && !listener.has_events() {
            listener.outcome = EventOutcome::default();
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

    pub fn poll(
        &self,
        id: EventSubscriptionId,
        account: String,
        url: Option<&str>,
    ) -> Option<Poll> {
        let its = self.subscriptions.get(&id)?;
        let cursor = its.progress.cursor.clone();
        let is_another = its.progress.polled_ms.is_some() && its.progress.account != account;
        let webhook = its.progress.webhook.as_ref();
        let replays = webhook.is_some_and(|its| its.is_to_replay) && cursor.is_some();
        let ends_url = webhook.and_then(|its| its.url.clone());
        let ends_url = ends_url.filter(|its| replays || Some(its.as_str()) != url);
        Some(Poll {
            owner: its.owner,
            thread: its.thread,
            name: its.name.clone(),
            arguments: its.arguments.clone(),
            has_dropped_cursor: is_another,
            cursor: cursor.filter(|_| !is_another),
            account,
            ends_url,
        })
    }

    pub fn receive(
        &mut self,
        id: EventSubscriptionId,
        arrived: Arrived,
        now_ms: u64,
        has_access: impl Fn(ThreadId) -> bool,
    ) -> Vec<(AutomationId, EventOutcome)> {
        let usual_ms = match self.is_requested(id, now_ms) {
            true => SHORTEST_INTERVAL_MS,
            false => USUAL_AUTOMATIC_INTERVAL_MS,
        };
        let Some(subscription) = self.subscriptions.get_mut(&id) else {
            return vec![];
        };
        let progress = &mut subscription.progress;
        let missed_since_ms = progress.missed_since_ms(&arrived, now_ms);
        let Arrived {
            account,
            sent_cursor,
            page,
            lease,
            ..
        } = arrived;
        let is_first = progress.polled_ms.is_none() && !sent_cursor;
        let most = MOST_EVENTS as usize;
        let unread = page.events.len().saturating_sub(most) as u64;
        let new = progress.take_new(page.events.into_iter().take(most));
        let cursor = page.cursor.filter(|its| its.len() <= LARGEST_CURSOR);
        let has_moved = !new.is_empty() || progress.cursor != cursor;
        let has_more = page.has_more && has_moved && cursor.is_some();
        let pages = match has_more && progress.pages + 1 < MOST_PAGES {
            true => progress.pages + 1,
            false => 0,
        };
        let is_polled = lease.is_none();
        let (mut webhook, interval_ms) = match lease {
            Some(lease) => {
                let (webhook, renews_in_ms) = progress.leased(lease, sent_cursor, now_ms);
                (Some(webhook), renews_in_ms)
            }
            None if pages > 0 => (None, NEXT_PAGE_MS),
            None => {
                let asked_ms = page.next_poll_ms.unwrap_or(usual_ms);
                (
                    None,
                    asked_ms.clamp(SHORTEST_INTERVAL_MS, LONGEST_INTERVAL_MS),
                )
            }
        };
        let replays_from = webhook.as_ref().filter(|its| its.is_to_replay);
        let replays_from = replays_from.and_then(|its| its.leased_cursor.clone());
        let cursor = replays_from.or(cursor);
        if let Some(webhook) = &mut webhook {
            webhook.leased_cursor.clone_from(&cursor);
        }
        *progress = Progress {
            account,
            cursor,
            pages,
            polled_ms: Some(now_ms),
            expected_ms: now_ms + interval_ms,
            next_ms: now_ms + interval_ms,
            failures: 0,
            was_not_found: false,
            recent: std::mem::take(&mut progress.recent),
            webhook,
        };
        let news = News {
            events: new,
            unread,
            missed_since_ms,
            is_first,
            has_more: has_more || !is_polled,
            is_gap: !is_polled && missed_since_ms.is_some(),
        };
        self.distribute(id, &news, now_ms, has_access)
    }

    fn distribute(
        &mut self,
        id: EventSubscriptionId,
        news: &News,
        now_ms: u64,
        has_access: impl Fn(ThreadId) -> bool,
    ) -> Vec<(AutomationId, EventOutcome)> {
        for (thread, listener) in self.listeners_of_mut(id) {
            if has_access(thread) {
                let Listener {
                    membership,
                    outcome,
                    ..
                } = listener;
                membership.receives(news, outcome, now_ms, fits_a_wait);
            }
        }
        let mut received = vec![];
        for (automation, (subscription, membership)) in &mut self.automations {
            if *subscription == id {
                let mut outcome = EventOutcome::default();
                membership.receives(news, &mut outcome, now_ms, |_, _| true);
                received.push((*automation, outcome));
            }
        }
        received.retain(|(_, outcome)| !outcome.is_empty());
        received
    }

    pub fn receive_webhook(
        &mut self,
        id: EventSubscriptionId,
        its: WebhookNews,
        now_ms: u64,
        has_access: impl Fn(ThreadId) -> bool,
    ) -> Vec<(AutomationId, EventOutcome)> {
        let Some(subscription) = self.subscriptions.get_mut(&id) else {
            return vec![];
        };
        let progress = &mut subscription.progress;
        let Some(webhook) = &mut progress.webhook else {
            return vec![];
        };
        if webhook.messages.contains(&its.message) {
            return vec![];
        }
        webhook.messages.push_back(its.message);
        keep_newest(&mut webhook.messages);
        let is_to_replay = webhook.is_to_replay;
        let is_gap = its.event.is_none();
        let cursor = its.cursor.filter(|its| its.len() <= LARGEST_CURSOR);
        if cursor.is_some() && !is_to_replay {
            progress.cursor = cursor;
        }
        let news = News {
            events: progress.take_new(its.event),
            unread: 0,
            missed_since_ms: progress.polled_ms.filter(|_| is_gap),
            is_first: false,
            has_more: true,
            is_gap,
        };
        self.distribute(id, &news, now_ms, has_access)
    }

    pub fn has_reconnected(&mut self, offline_since_ms: Option<u64>, now_ms: u64) {
        for subscription in self.subscriptions.values_mut() {
            let progress = &mut subscription.progress;
            let Some(webhook) = progress.webhook.as_mut() else {
                continue;
            };
            progress.next_ms = now_ms;
            let Some(polled_ms) = progress.polled_ms else {
                continue;
            };
            let since_ms = offline_since_ms.unwrap_or(polled_ms);
            webhook.is_to_replay |= progress.cursor.is_some();
            let before_ms = webhook.missed_since_ms.unwrap_or(since_ms);
            webhook.missed_since_ms = Some(since_ms.min(before_ms));
        }
    }

    pub fn webhook_url(&self, id: EventSubscriptionId) -> Option<&str> {
        self.webhook_of(id)?.url.as_deref()
    }

    pub fn webhook_of(&self, id: EventSubscriptionId) -> Option<&Webhook> {
        self.subscriptions.get(&id)?.progress.webhook.as_ref()
    }

    pub fn is_by_webhook(&self, id: EventSubscriptionId) -> bool {
        self.webhook_of(id).is_some()
    }

    pub fn webhooks_without(
        &self,
        now: &Self,
        parent: impl Fn(ThreadId) -> Option<ThreadId>,
    ) -> Vec<EndedWebhook> {
        let all = self.subscriptions.iter();
        let ended = all.filter(|(id, _)| !now.is_by_webhook(**id));
        let ended = ended.filter_map(|(id, its)| {
            Some(EndedWebhook {
                subscribed: its.asked(),
                parent: its.thread.and_then(&parent),
                url: self.webhook_url(*id)?.to_owned(),
            })
        });
        ended.collect()
    }

    pub fn deliver_by(&mut self, id: EventSubscriptionId, is_webhook: bool, now_ms: u64) {
        if let Some(its) = self.subscriptions.get_mut(&id) {
            its.progress.webhook = is_webhook.then(Webhook::default);
            (its.progress.next_ms, its.progress.expected_ms) = (now_ms, now_ms);
        }
    }

    pub fn is_terminated(&mut self, id: EventSubscriptionId, now_ms: u64) {
        let its = self.subscriptions.get_mut(&id);
        if let Some(webhook) = its.and_then(|its| its.progress.webhook.as_mut()) {
            webhook.url = None;
            webhook.missed_since_ms = webhook.missed_since_ms.or(Some(now_ms));
        }
        self.fail(id, None, now_ms);
    }

    fn back_off(&mut self, id: EventSubscriptionId, retry_after_ms: Option<u64>, now_ms: u64) {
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

    pub fn fail(&mut self, id: EventSubscriptionId, retry_after_ms: Option<u64>, now_ms: u64) {
        self.back_off(id, retry_after_ms, now_ms);
        let its = self.subscriptions.get_mut(&id);
        if let Some(webhook) = its.and_then(|its| its.progress.webhook.as_mut()) {
            webhook.refusals = 0;
        }
    }

    pub fn fail_as_refused(&mut self, id: EventSubscriptionId, now_ms: u64) -> bool {
        self.back_off(id, None, now_ms);
        let subscription = self.subscriptions.get_mut(&id);
        let Some(webhook) = subscription.and_then(|its| its.progress.webhook.as_mut()) else {
            return false;
        };
        webhook.refusals = webhook.refusals.saturating_add(1);
        !webhook.was_accepted && webhook.refusals >= MOST_FIRST_REFUSALS
    }

    pub fn rest(&mut self, id: EventSubscriptionId, now_ms: u64) {
        self.back_off(id, Some(LONGEST_RETRY_AFTER_MS), now_ms);
    }

    pub fn note_availability(
        &mut self,
        id: EventSubscriptionId,
        was_unavailable: bool,
        now_ms: u64,
    ) {
        let Some(its) = self.subscriptions.get_mut(&id) else {
            return;
        };
        if let Some(webhook) = &mut its.progress.webhook {
            webhook.was_unavailable = was_unavailable;
            its.progress.next_ms = match was_unavailable {
                true => now_ms + LONGEST_RETRY_AFTER_MS,
                false => now_ms,
            };
        }
    }

    pub fn fail_as_not_found(&mut self, id: EventSubscriptionId, now_ms: u64) -> bool {
        self.fail(id, None, now_ms);
        let subscription = self.subscriptions.get_mut(&id);
        subscription.is_some_and(|its| std::mem::replace(&mut its.progress.was_not_found, true))
    }

    pub fn end(&mut self, id: EventSubscriptionId, why: &str, is_over: impl Fn(ThreadId) -> bool) {
        for (thread, listener) in self.listeners_of_mut(id) {
            let waits = !listener.waits.is_empty() || !listener.is_automatic;
            if waits && is_over(thread) && listener.outcome.ended.is_none() {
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
            let is_forgotten = its.forgotten_ms().is_some_and(|at| now_ms >= at);
            let goes_on = its.is_automatic || its.is_withdrawn;
            if goes_on && is_forgotten {
                its.drop_waits(now_ms, |_| true);
            }
            goes_on || !is_told && !is_forgotten
        });
        let threads = self.listeners.keys().map(|(id, _)| *id);
        let automations = self.automations.values().map(|(id, _)| *id);
        let used: BTreeSet<_> = threads.chain(automations).collect();
        self.subscriptions.retain(|id, _| used.contains(id));
    }
}

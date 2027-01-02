mod book;
mod store;

pub use book::{Arrived, Book, EventWait, MOST_AUTOMATIC, MOST_EVENTS, Poll, Subscribed};
pub use store::{AUTOMATION_TABLES, TABLES, THREAD_SUBSCRIPTIONS};

use crate::{Result, Step, View, base::Tx};
use meh_link::shared::ToolOwner;
use meh_proto::id::{DeviceId, EventSubscriptionId, ThreadId};
use std::collections::BTreeMap;

const MOST_POLLS_OF_ONE_OWNER: usize = 2;
const MOST_AUTOMATIC_POLLS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Polling {
    owner: ToolOwner,
    until_ms: u64,
    is_automatic: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    book: Book,
    polling: BTreeMap<EventSubscriptionId, Polling>,
    rate_limited_until: BTreeMap<(ToolOwner, bool), u64>,
    online_since: BTreeMap<DeviceId, u64>,
}

impl State {
    pub fn book(&self) -> &Book {
        &self.book
    }

    pub fn come_online(&mut self, device: DeviceId, now_ms: u64) {
        self.online_since.insert(device, now_ms);
    }

    pub fn online_since(&self, device: DeviceId) -> Option<u64> {
        self.online_since.get(&device).copied()
    }

    pub fn has_room(&self, owner: ToolOwner, is_automatic: bool, now_ms: u64) -> bool {
        let is_there = |id: &EventSubscriptionId| self.book.subscriptions.contains_key(id);
        let polling = self.polling.iter().filter(|(id, _)| is_there(id));
        let polling = polling.map(|(_, its)| its);
        let polling = polling.filter(|its| its.until_ms > now_ms);
        let of_owner = polling.clone().filter(|its| its.owner == owner).count();
        let automatic = polling.filter(|its| its.is_automatic).count();
        match is_automatic {
            true => of_owner + 1 < MOST_POLLS_OF_ONE_OWNER && automatic < MOST_AUTOMATIC_POLLS,
            false => of_owner < MOST_POLLS_OF_ONE_OWNER,
        }
    }

    pub fn begin_poll(
        &mut self,
        id: EventSubscriptionId,
        owner: ToolOwner,
        is_automatic: bool,
        until_ms: u64,
    ) {
        let polling = Polling {
            owner,
            until_ms,
            is_automatic,
        };
        let subscriptions = &self.book.subscriptions;
        self.polling.retain(|id, _| subscriptions.contains_key(id));
        self.polling.insert(id, polling);
    }

    pub fn began_as_automatic(&self, id: EventSubscriptionId) -> bool {
        self.polling.get(&id).is_some_and(|its| its.is_automatic)
    }

    pub fn overdue_automatic(
        &self,
        after: EventSubscriptionId,
        now_ms: u64,
    ) -> Option<EventSubscriptionId> {
        self.book.overdue_automatic(now_ms, |id, owner| {
            id != after
                && !self.polling.contains_key(&id)
                && self.has_room(owner, true, now_ms)
                && self.limited_until(owner, true) <= now_ms
        })
    }

    pub fn end_poll(&mut self, id: EventSubscriptionId) {
        self.polling.remove(&id);
    }

    pub fn limited_until(&self, owner: ToolOwner, is_automatic: bool) -> u64 {
        let until = |of| self.rate_limited_until.get(&(owner, of)).copied();
        let requested_ms = until(false).unwrap_or_default();
        match is_automatic {
            true => requested_ms.max(until(true).unwrap_or_default()),
            false => requested_ms,
        }
    }

    pub fn limit(&mut self, owner: ToolOwner, is_automatic: bool, until_ms: u64) {
        let until = self.rate_limited_until.entry((owner, is_automatic));
        let until = until.or_default();
        *until = (*until).max(until_ms);
    }
}

pub fn load(tx: &Tx) -> Result<State> {
    Ok(State {
        book: store::load(tx)?,
        ..State::default()
    })
}

pub fn of<'a>(view: &'a View) -> &'a Book {
    view.mine::<State>().book()
}

pub fn edit<T>(step: &mut Step, change: impl FnOnce(&mut Book) -> T) -> Result<T> {
    let staged = step.staged::<Book>();
    let before = staged.unwrap_or(&step.mine::<State>().book).clone();
    let mut now = before.clone();
    let answer = change(&mut now);
    now.forget_unused(step.now_ms());
    if now != before {
        store::save(step.tx(), &before, &now)?;
        step.stage(now.clone());
        step.change(move |state: &mut State| state.book = now);
    }
    Ok(answer)
}

pub fn thread_is_gone(step: &mut Step, thread: ThreadId) -> Result<()> {
    match step.mine::<State>().book.has_thread(thread) {
        true => edit(step, |book| book.forget_thread(thread)),
        false => Ok(()),
    }
}

#[cfg(test)]
mod tests;

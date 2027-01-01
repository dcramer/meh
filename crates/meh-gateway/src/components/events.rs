mod book;
mod store;

pub use book::{Arrived, Book, EventWait, MOST_EVENTS, Poll, Subscribed};
pub use store::{AUTOMATION_TABLES, TABLES};

use crate::{Result, Step, View, base::Tx};
use meh_link::shared::ToolOwner;
use meh_proto::id::{DeviceId, EventSubscriptionId, ThreadId};
use std::collections::BTreeMap;

const MOST_POLLS_OF_ONE_OWNER: usize = 2;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    book: Book,
    polling: BTreeMap<EventSubscriptionId, (ToolOwner, u64)>,
    rate_limited_until: BTreeMap<ToolOwner, u64>,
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

    pub fn has_room(&self, owner: ToolOwner, now_ms: u64) -> bool {
        let polling = self.polling.values();
        let of_it = polling.filter(|(its, until_ms)| *its == owner && *until_ms > now_ms);
        of_it.count() < MOST_POLLS_OF_ONE_OWNER
    }

    pub fn begin_poll(&mut self, id: EventSubscriptionId, owner: ToolOwner, until_ms: u64) {
        self.polling.insert(id, (owner, until_ms));
    }

    pub fn end_poll(&mut self, id: EventSubscriptionId) {
        self.polling.remove(&id);
    }

    pub fn limited_until(&self, owner: ToolOwner) -> u64 {
        self.rate_limited_until
            .get(&owner)
            .copied()
            .unwrap_or_default()
    }

    pub fn limit(&mut self, owner: ToolOwner, until_ms: u64) {
        let until = self.rate_limited_until.entry(owner).or_default();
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

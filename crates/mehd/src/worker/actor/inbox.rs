use super::{Actor, words::news_of};
use crate::{
    store::{
        Change,
        inbox::{Body, Id, Item, ItemChange, NewItem, Seen},
    },
    worker::{MOST_WAITS, Over, Result, WorkerError},
};
use meh_proto::{
    event::{Awaited, EventKind, SubthreadEnd, Wait, WaitEnd},
    id::WaitId,
};

impl Actor {
    pub(super) fn waiting_items(&self) -> Vec<Item> {
        let thread = self.thread;
        match self.shared.store.with(|store| store.waiting(thread)) {
            Ok(items) => items,
            Err(error) => {
                meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't read what a thread has to hear");
                vec![]
            }
        }
    }

    pub(super) fn take_in(&mut self) {
        let taken = self.show_whats_new();
        self.has_missed_news = taken.is_err();
        if let Err(error) = taken {
            meh_telemetry::report!(error, "gen_ai.conversation.id" = %self.thread, "couldn't take in what happened elsewhere");
        }
    }

    fn show_whats_new(&mut self) -> Result<()> {
        let (change, _) = self.whats_new()?;
        if change.is_empty() {
            return Ok(());
        }
        self.commit(change)
    }

    fn whats_new(&self) -> Result<(Change, Vec<Item>)> {
        let (thread, store) = (self.thread, &self.shared.store);
        let (mut change, mut still_waiting) = (Change::default(), vec![]);
        for item in store.with(|store| store.waiting(thread))? {
            let Body::Over { finished, .. } = &item.body else {
                still_waiting.push(item);
                continue;
            };
            if item.event.is_some() {
                still_waiting.push(item);
                continue;
            }
            let is_covered = store.with(|store| store.is_covered(thread, &item))?;
            if is_covered {
                change
                    .items
                    .push(ItemChange::Withdraw(vec![item.id.clone()]));
            }
            change.items.push(ItemChange::Show {
                id: item.id.clone(),
                by: change.events.len(),
            });
            change.events.push(EventKind::SubthreadFinished {
                thread: finished.thread,
                title: finished.title.clone(),
                summary: finished.summary.clone(),
                end: finished.end,
                waits_for_you: finished.waits_for_you,
            });
            if !is_covered {
                still_waiting.push(item);
            }
        }
        Ok((change, still_waiting))
    }

    pub(super) fn tell(&mut self, events: Vec<EventKind>, item: NewItem) -> Result<()> {
        let shown_by = (!events.is_empty()).then_some(0);
        self.commit(Change {
            events,
            items: vec![ItemChange::Put { item, shown_by }],
            ..Change::default()
        })
    }

    pub(super) fn wait_for(&mut self, wait: Wait) -> Result<()> {
        let waits = self.summary.waits.iter();
        let replaced = waits.filter(|old| old.what.is_same_as(&wait.what));
        let replaced: Vec<_> = replaced.map(|old| old.id).collect();
        if self.summary.waits.len() - replaced.len() >= MOST_WAITS {
            return Err(WorkerError::TooManyWaits);
        }
        let over = replaced.into_iter().map(|id| {
            let (end, note) = (WaitEnd::Cancelled, String::new());
            EventKind::WaitOver { id, end, note }
        });
        self.commit(Change {
            events: [EventKind::Waiting(wait)].into_iter().chain(over).collect(),
            ..Change::default()
        })
    }

    pub(super) fn cancel_wait(&mut self, id: WaitId) -> Result<()> {
        let found = self.summary.waits.iter().find(|wait| wait.id == id);
        let text = found.ok_or(WorkerError::NoWait)?.text.clone();
        let (end, note) = (WaitEnd::Cancelled, format!("Stopped waiting for {text}."));
        let item = NewItem {
            id: Id::Is(format!("wait:{id}")),
            body: Body::WaitCancelled { text },
            starts: false,
        };
        let over = EventKind::WaitOver { id, end, note };
        self.tell(vec![over], item)
    }

    pub(super) fn waits_are_over(&mut self, over: Vec<Over>) -> Result<()> {
        let (mut change, mut known) = self.whats_new()?;
        for mut over in over {
            let wait = self.summary.waits.iter().find(|wait| wait.id == over.id);
            let Some(wait) = wait else { continue };
            if matches!(wait.what, Awaited::Threads { .. }) {
                let taken = take_in_news(&mut over, &mut known);
                change.items.push(ItemChange::Withdraw(taken));
            }
            change.items.push(ItemChange::Put {
                item: NewItem {
                    id: Id::Is(format!("wait:{}", over.id)),
                    body: Body::WaitOver {
                        note: over.note.clone(),
                        detail: over.detail,
                        covers: over.covers,
                    },
                    starts: true,
                },
                shown_by: Some(change.events.len()),
            });
            change.events.push(EventKind::WaitOver {
                id: over.id,
                end: over.end,
                note: over.note,
            });
        }
        if change.is_empty() {
            return Ok(());
        }
        self.commit(change)
    }
}

fn take_in_news(over: &mut Over, known: &mut Vec<Item>) -> Vec<String> {
    let mut taken = vec![];
    known.retain(|item| {
        let Body::Over { finished, .. } = &item.body else {
            return true;
        };
        let Some(seen) = over.covers.get_mut(&finished.thread) else {
            return true;
        };
        if finished.line.is_some_and(|line| line > seen.line) {
            return true;
        }
        taken.push(item.id.clone());
        if *seen != Seen::DELETED || finished.end != SubthreadEnd::Stopped {
            over.detail.push('\n');
            over.detail.push_str(&news_of(finished));
        }
        if finished.waits_for_you && !seen.needs_you {
            seen.needs_you = true;
            over.note = format!("\"{}\" needs you.", finished.title);
        }
        false
    });
    taken
}

use super::Actor;
use crate::{
    store::{
        Change, Local,
        inbox::{Body, Id, Item, ItemChange, NewItem, Seen, news_of},
    },
    worker::{MOST_WAITS, Over, Result, WorkerError},
};
use meh_proto::{
    event::{Awaited, EventKind, SubthreadEnd, Wait, WaitEnd},
    id::WaitId,
    thread::WaitsForYou,
    words,
};

pub(in crate::worker) const MOST_WAKES: u32 = 8;

pub(in crate::worker) fn waits_for_you(why: WaitsForYou) -> String {
    let what = match why {
        WaitsForYou::OutOfTurns => format!("It had {MOST_WAKES} turns without you"),
        WaitsForYou::YouStoppedIt => "You stopped it".to_owned(),
        WaitsForYou::AThreadStoppedIt => "Another thread stopped it".to_owned(),
        WaitsForYou::Failed => "It couldn't go on before".to_owned(),
        WaitsForYou::CutOff => "It kept being cut off".to_owned(),
        WaitsForYou::NoRoom => "The disk was full".to_owned(),
        WaitsForYou::Archived => "It was archived".to_owned(),
        WaitsForYou::Unknown => "It was held".to_owned(),
    };
    format!("{what}, so now it waits for you.")
}

pub(super) fn now_waits_for_you(why: WaitsForYou, news: &str) -> [EventKind; 2] {
    let waits = waits_for_you(why);
    let unread = EventKind::Unread {
        unread: true,
        because: Some(format!("{news} {waits}").trim().to_owned()),
    };
    let note = EventKind::Note {
        text: waits,
        waits_for_you: true,
    };
    [unread, note]
}

pub(super) fn wrote(senders: &[String]) -> String {
    if senders.is_empty() {
        return String::new();
    }
    format!("{} wrote to it.", words::all(senders))
}

pub(super) fn lets_in(why: WaitsForYou, is_from_a_person: bool, is_from_a_thread: bool) -> bool {
    is_from_a_person || (is_from_a_thread && !why.needs_a_person())
}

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

    pub(super) fn wait_behind(&self, local: &Local, change: &mut Change, news: &str) {
        let brings_back = |kind: &EventKind| matches!(kind, EventKind::UserMessage { .. });
        let is_open = self.summary.archived.is_none() || change.events.iter().any(brings_back);
        if let Some(why) = local.waits_for_you.filter(|_| is_open) {
            change.events.extend(now_waits_for_you(why, news));
        }
    }

    pub(super) fn tell(&mut self, events: Vec<EventKind>, item: NewItem, news: &str) -> Result<()> {
        let starts = item.starts;
        let shown_by = (!events.is_empty()).then_some(0);
        let mut change = Change {
            events,
            items: vec![ItemChange::Put { item, shown_by }],
            ..Change::default()
        };
        if starts {
            self.wait_behind(&self.local, &mut change, news);
        }
        self.commit(change)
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
        self.tell(vec![over], item, "")
    }

    pub(super) fn waits_are_over(&mut self, over: Vec<Over>) -> Result<()> {
        let ((mut change, mut known), mut notes) = (self.whats_new()?, vec![]);
        for mut over in over {
            let wait = self.summary.waits.iter().find(|wait| wait.id == over.id);
            let Some(wait) = wait else { continue };
            if matches!(wait.what, Awaited::Threads { .. }) {
                let taken = take_in_news(&mut over, &mut known);
                change.items.push(ItemChange::Withdraw(taken));
            }
            notes.push(over.note.clone());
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
        if !notes.is_empty() {
            self.wait_behind(&self.local, &mut change, &notes.join(" "));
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

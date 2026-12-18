use super::{Actor, MOST_NOTED, MOST_WAKES, cut, most_of_each, note, now_waits_for_you};
use crate::{
    now_ms,
    store::{
        Change,
        inbox::{Body, Item, ItemChange, NewItem, Seen, news_of},
    },
    worker::{Over, Result, WorkerError},
};
use meh_proto::{
    content::Block,
    event::{Awaited, EventKind, SubthreadEnd},
    id::MessageId,
};

pub(super) fn words_of(items: &[Item]) -> Option<String> {
    let words: Vec<_> = items.iter().map(Item::words).collect();
    let most = most_of_each(&words, MOST_NOTED);
    let words: Vec<_> = words.iter().map(|words| cut(words, most)).collect();
    (!words.is_empty()).then(|| words.join("\n\n"))
}

pub(super) struct Along {
    block: Option<Block>,
    pub(super) ids: Vec<String>,
}

impl Along {
    pub(super) fn new(items: &[Item]) -> Self {
        Self {
            block: words_of(items).as_deref().map(note),
            ids: items.iter().map(|item| item.id.clone()).collect(),
        }
    }

    pub(super) fn join(&self, content: &mut Vec<Block>, first: bool) {
        if let Some(block) = &self.block {
            content.insert(if first { 0 } else { content.len() }, block.clone());
        }
    }

    pub(super) fn leave(&mut self, content: &mut Vec<Block>) -> bool {
        let Some(block) = self.block.take() else {
            return false;
        };
        content.retain(|its| *its != block);
        true
    }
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

    pub(super) fn starts(&self, item: &Item) -> bool {
        item.starts && item.place > self.local.held_items
    }

    pub(super) fn hold_items(&mut self) {
        let thread = self.thread;
        if let Ok(last) = self.shared.store.with(|store| store.last_place(thread)) {
            self.local.held_items = last;
        }
    }

    pub(super) fn hand(&mut self, ids: Vec<String>) -> bool {
        if ids.is_empty() {
            return true;
        }
        let handover = MessageId::made_at(now_ms()).to_string();
        let handed = self.commit(Change {
            items: vec![ItemChange::Hand {
                ids,
                handover: handover.clone(),
            }],
            ..Change::default()
        });
        if let Err(error) = handed {
            meh_telemetry::report!(error, "gen_ai.conversation.id" = %self.thread, "couldn't note what an agent is told");
            self.has_missed_news = true;
            return false;
        }
        self.handover = Some(handover);
        true
    }

    pub(super) fn come_back(&mut self, ids: Vec<String>, is_doubtful: bool) {
        self.unsaved_items
            .push(ItemChange::TheseComeBack { ids, is_doubtful });
        self.save();
    }

    pub(super) fn has_heard(&mut self) {
        let was_handed = self.handover.take().is_some();
        if was_handed {
            self.unsaved_items.push(ItemChange::Heard);
        }
        if self.local.unheard.take().is_some() || was_handed {
            self.save();
        }
    }

    pub(super) fn tell_if_its_over(&mut self) {
        let settled = self.commit(Change {
            settles: true,
            ..Change::default()
        });
        self.may_owe_news = settled.is_err();
        if let Err(error) = settled {
            meh_telemetry::report!(error, "gen_ai.conversation.id" = %self.thread, "couldn't tell a thread its subthread finished");
        }
    }

    pub(super) fn take_in(&mut self) {
        self.has_missed_news = false;
        if let Err(error) = self.show_whats_new() {
            meh_telemetry::report!(error, "gen_ai.conversation.id" = %self.thread, "couldn't take in what happened elsewhere");
            self.has_missed_news = true;
        }
    }

    fn show_whats_new(&mut self) -> Result<()> {
        let (thread, mut change) = (self.thread, Change::default());
        let store = &self.shared.store;
        for item in store.with(|store| store.waiting(thread))? {
            let Body::Over { finished, .. } = &item.body else {
                continue;
            };
            if item.event.is_some() {
                continue;
            }
            if store.with(|store| store.is_covered(thread, &item))? {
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
        }
        if change.events.is_empty() {
            return Ok(());
        }
        self.commit(change)
    }

    pub(super) fn waits_are_over(&mut self, over: Vec<Over>) -> Result<()> {
        self.show_whats_new()?;
        let mut known = self.shared.store.with(|store| store.waiting(self.thread))?;
        let (mut change, mut notes, mut details) = (Change::default(), vec![], vec![]);
        for mut over in over {
            let wait = self.summary.waits.iter().find(|wait| wait.id == over.id);
            let Some(wait) = wait else { continue };
            if matches!(wait.what, Awaited::Threads { .. }) {
                let taken = take_in_news(&mut over, &mut known);
                change.items.push(ItemChange::Withdraw(taken));
                change.items.push(ItemChange::Put {
                    item: NewItem {
                        id: format!("wait:{}", over.id),
                        body: Body::WaitOver {
                            note: over.note.clone(),
                            detail: over.detail,
                            covers: over.covers,
                        },
                        starts: true,
                    },
                    shown_by: change.events.len(),
                });
            } else {
                notes.push(over.note.clone());
                details.push(over.detail);
            }
            change.events.push(EventKind::WaitOver {
                id: over.id,
                end: over.end,
                note: over.note,
            });
        }
        if change.events.is_empty() {
            return Ok(());
        }
        let before = self.local.clone();
        let has_no_turns_left = !self.summary.as_stored().running && self.local.wakes >= MOST_WAKES;
        let waits_for_you = !details.is_empty() && has_no_turns_left;
        if waits_for_you {
            self.local.notes.push(details.join("\n\n"));
            change.events.extend(now_waits_for_you(&notes.join(" ")));
        } else if !details.is_empty() {
            self.nudge(details.join("\n\n"));
        }
        change.local = Some(self.local.clone());
        if let Err(error) = self.commit(change) {
            self.local = before;
            return Err::<(), WorkerError>(error);
        }
        if waits_for_you {
            self.alert_that_it_waits(&notes.join(" "));
        }
        Ok(())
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

use super::{Actor, item_text::format_subthread_update};
use crate::{
    now_ms,
    store::{
        Change, SavedToolCall,
        inbox::{Body, Id, Item, ItemChange, NewItem},
    },
    worker::{Result, WorkerError, outdated},
};
use meh_link::api::ThreadCommand;
use meh_proto::{
    event::{Awaited, EventKind, SubthreadEnd, Wait},
    id::WaitId,
};
use meh_thread::{
    ExternalUpdate, News, Over, PrNotification, PrSnapshot, ReconcileResult, ThreadContext,
    Unheard, begins, reconcile,
};

impl Actor {
    pub(super) fn waiting_items(&self) -> Vec<Item> {
        let thread = self.thread;
        match self.pending_inbox_items() {
            Ok(items) => items,
            Err(error) => {
                meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't read what a thread has to hear");
                vec![]
            }
        }
    }

    pub(super) fn paused_items(&self) -> Vec<Item> {
        let thread = self.thread;
        match self.shared.store.with(|store| store.paused(thread)) {
            Ok(items) => items,
            Err(error) => {
                meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't read what a thread has paused");
                vec![]
            }
        }
    }

    pub(super) fn take_in(&mut self) {
        if let Err(error) = self.show_whats_new() {
            meh_telemetry::report!(error, "gen_ai.conversation.id" = %self.thread, "couldn't take in what happened elsewhere");
        }
    }

    pub(super) fn keeps_in_mind(&mut self, fact: ExternalUpdate) {
        self.facts.retain(|older| !fact.replaces(older));
        self.facts.push_back(fact);
    }

    pub(super) fn show_whats_new(&mut self) -> Result<()> {
        let shown = self.show_each_fact();
        self.has_missed_news = shown.is_err();
        self.has_to_save_first = shown.as_ref().is_err_and(may_pass);
        shown
    }

    fn show_each_fact(&mut self) -> Result<()> {
        self.write_unsaved()?;
        self.tell_of_new_tools()?;
        loop {
            let fact = self.facts.front().cloned();
            let waits = self.summary.waits.clone();
            let shown = self.decide(&waits, vec![], fact.as_ref(), None);
            if !shown.as_ref().is_err_and(may_pass) {
                self.facts.pop_front();
            }
            shown?;
            if self.facts.is_empty() {
                return Ok(());
            }
        }
    }

    fn decide(
        &mut self,
        waits: &[Wait],
        begins: Vec<EventKind>,
        fact: Option<&ExternalUpdate>,
        tool_call: Option<SavedToolCall>,
    ) -> Result<()> {
        let (mut change, still_waiting) = self.whats_new()?;
        change.events.extend(begins);
        change.tool_calls.extend(tool_call);
        let mut asks_you = None;
        if fact.is_some() || !waits.is_empty() {
            let tries = self.next_local().tries;
            let store = &self.shared.store;
            let known = ThreadContext {
                thread: self.thread,
                summary: &self.summary,
                hold: &self.local.hold,
                waits,
                its: store.with(|store| store.pull_requests(self.thread))?,
                approvals: &self.local.approvals_told,
                fixes_itself: self.shared.fixes_itself(),
                tries: &tries,
                unheard: still_waiting.iter().filter_map(Item::unheard).collect(),
                now_ms: now_ms(),
            };
            let decided = reconcile(known, fact);
            asks_you.clone_from(&decided.asks_you);
            if decided.tries.is_some() || decided.approvals.is_some() {
                let mut local = self.next_local();
                local.tries = decided.tries.clone().unwrap_or(local.tries);
                local.approvals_told = decided.approvals.clone().unwrap_or(local.approvals_told);
                change.local = Some(local);
            }
            change.and(changes(decided));
        }
        let says_it_waits = self.says_it_waits(&change, &self.local.hold);
        let asks_you =
            asks_you.filter(|_| says_it_waits.is_none() && self.summary.parent.is_none());
        let unread = asks_you.map(|because| EventKind::Unread {
            unread: true,
            because: Some(because),
        });
        change.events.extend(unread);
        if !change.is_empty() {
            self.commit(change)?;
        }
        Ok(())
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
                shown: finished.shown.as_deref().cloned(),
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

    pub(super) async fn wait_for(
        &mut self,
        new: Vec<Wait>,
        tool_call: Option<SavedToolCall>,
    ) -> Result<()> {
        let is_for_checks = |wait: &Wait| matches!(wait.what, Awaited::Checks { .. });
        let is_for_checks = new.iter().any(is_for_checks);
        let (mut waits, mut events) = (self.summary.waits.clone(), vec![]);
        for wait in new {
            let (now, began) = begins(&waits, wait).ok_or(WorkerError::TooManyWaits)?;
            waits = now;
            events.extend(began);
        }
        let mut seen = vec![];
        if is_for_checks {
            let store = &self.shared.store;
            for its in store.with(|store| store.pull_requests(self.thread))? {
                let outdated = outdated(self.local.repo.clone(), &its.known).await?;
                seen.push(PrSnapshot {
                    pr: Box::new(its.known),
                    outdated,
                    at_ms: None,
                    looked: None,
                });
            }
        }
        let fact = (!seen.is_empty()).then_some(ExternalUpdate::PullRequests(seen));
        self.decide(&waits, events, fact.as_ref(), tool_call)
    }

    pub(super) fn cancel_wait(&mut self, id: WaitId) -> Result<()> {
        let found = self.summary.waits.iter().find(|wait| wait.id == id);
        let asked = ThreadCommand::CancelWait { wait: id };
        let over = asked.changes(&self.summary);
        let Some((text, over)) = found.map(|wait| wait.text.clone()).zip(over) else {
            return Ok(());
        };
        let item = NewItem {
            id: Id::Is(format!("wait:{id}")),
            body: Body::WaitCancelled { text },
            starts: false,
        };
        self.tell(vec![over], item)
    }
}

impl Item {
    pub(in crate::worker) fn unheard(&self) -> Option<Unheard> {
        let mut ends_a_wait = false;
        let is = match &self.body {
            Body::PullRequest(news) => News::ItsPullRequest(vec![news.clone()]),
            Body::WaitOver { news, .. } if !news.is_empty() => {
                ends_a_wait = true;
                News::ItsPullRequest(news.clone())
            }
            Body::Over { finished, .. } => News::Another {
                thread: finished.thread,
                line: finished.line,
                needs_you: finished.waits_for_you,
                was_stopped: finished.end == SubthreadEnd::Stopped,
                words: format_subthread_update(finished),
            },
            Body::WaitOver { .. }
            | Body::Events { .. }
            | Body::WaitCancelled { .. }
            | Body::Goal { .. }
            | Body::Message { .. }
            | Body::Answer { .. }
            | Body::Secret { .. }
            | Body::GoOn { .. }
            | Body::Lost { .. }
            | Body::Setup { .. }
            | Body::Emptied
            | Body::App { .. }
            | Body::Note { .. }
            | Body::Past { .. } => return None,
        };
        Some(Unheard {
            id: self.id.clone(),
            ends_a_wait,
            is,
        })
    }
}

fn may_pass(error: &WorkerError) -> bool {
    matches!(error, WorkerError::Store(error) if error.may_pass())
}

fn changes(decided: ReconcileResult) -> Change {
    let mut change = Change {
        events: decided.events,
        pull_requests: decided.its,
        ..Change::default()
    };
    if !decided.only_go_along.is_empty() {
        let its = ItemChange::OnlyGoAlong(decided.only_go_along);
        change.items.push(its);
    }
    if !decided.withdraws.is_empty() {
        change.items.push(ItemChange::Withdraw(decided.withdraws));
    }
    let news = decided.news.into_iter();
    change.items.extend(
        news.map(|PrNotification { news, shown_by }| ItemChange::Put {
            item: NewItem {
                id: Id::OfItsLine("pr"),
                starts: news.is_a_try,
                body: Body::PullRequest(news),
            },
            shown_by: Some(shown_by),
        }),
    );
    for over in decided.over {
        change.and(ends(over));
    }
    change
}

fn ends(over: Over) -> Change {
    let Some(first) = over.waits.first() else {
        return Change::default();
    };
    let notes = std::iter::once(over.note.clone()).chain(std::iter::repeat(String::new()));
    let mut events: Vec<_> = over
        .waits
        .iter()
        .zip(notes)
        .map(|(wait, note)| {
            let (id, end) = (wait.id, over.end);
            let taken = over.taken.clone();
            EventKind::WaitOver {
                id,
                end,
                note,
                taken,
            }
        })
        .collect();
    if let Some(next) = over.continue_with {
        events.push(EventKind::Waiting(next));
    }
    let mut items = vec![];
    if !over.takes_in.is_empty() {
        items.push(ItemChange::Withdraw(over.takes_in));
    }
    if over.wakes {
        let item = NewItem {
            id: Id::Is(format!("wait:{}", first.id)),
            body: Body::WaitOver {
                note: over.note,
                detail: over.detail,
                covers: over.covers,
                news: over.news,
                is_automatic: first.is_automatic,
            },
            starts: true,
        };
        items.push(ItemChange::Put {
            item,
            shown_by: Some(0),
        });
    }
    Change {
        events,
        items,
        ..Change::default()
    }
}

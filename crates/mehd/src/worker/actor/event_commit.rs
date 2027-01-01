use super::Actor;
use crate::{
    now_ms,
    runner::CloseWhen,
    store::{Change, Local, Renewal, SavedRun, Store, StoreError, Written, ends_a_turn},
    worker::{Result, Update},
};
use meh_daemon_common::formatting::format_sentence;
use meh_proto::{
    event::{CutOff, Event, EventKind, TurnEnd},
    thread::WaitsForYou,
    usage_totals::UsageTotals,
};

type Stored<T> = std::result::Result<T, StoreError>;

pub(super) struct Unsaved {
    at_ms: u64,
    change: Change,
}

impl Unsaved {
    pub(super) fn ends_the_turn(&self) -> bool {
        ends_the_turn(&self.change)
    }
}

pub(super) fn ends_the_turn(change: &Change) -> bool {
    let pauses = |kind: &EventKind| {
        matches!(
            kind,
            EventKind::Paused { .. } | EventKind::SignInNeeded { .. }
        )
    };
    let mut events = change.events.iter();
    events.any(|kind| ends_a_turn(kind) || pauses(kind))
}

impl Actor {
    pub(super) fn next_local(&self) -> Local {
        let unsaved = self.unsaved.as_ref();
        let next = unsaved.and_then(|unsaved| unsaved.change.local.as_ref());
        next.unwrap_or(&self.local).clone()
    }

    fn ready(&self, mut change: Change) -> Change {
        let mut local = change.local.take().unwrap_or_else(|| self.next_local());
        if let Some((run_id, seq)) = &self.pending_ack {
            let is_newer = local
                .run
                .as_ref()
                .is_none_or(|run| run.id != *run_id || run.acked < *seq);
            if is_newer {
                local.run = Some(SavedRun {
                    id: run_id.clone(),
                    acked: *seq,
                });
            }
        }
        let replaces = change.events.iter().any(|kind| match kind {
            EventKind::Asked { id, .. } => Some(*id) != local.elicitation,
            EventKind::SecretAsked(_) => true,
            _ => false,
        });
        let ends = ends_the_turn(&change);
        if ends || replaces {
            self.withdraw_form(&mut local, &mut change);
        }
        if ends {
            local.turn_unattended = false;
        }
        if ends && let Some(id) = local.native_form.take() {
            self.withdraw_field(id, &mut change);
        }
        for event in &change.events {
            if let EventKind::Answered { id, .. } | EventKind::QuestionWithdrawn { id, .. } = event
            {
                local.native_form.take_if(|current| current == id);
            }
        }
        if change.events.iter().any(ends_a_turn) {
            local.asks = None;
            local.needs_secret = None;
        }
        let archives = |kind: &EventKind| matches!(kind, EventKind::Archived { .. });
        if change.events.iter().any(archives) {
            local.unshown = None;
            local.unshown_secret = None;
            local.renewal = Renewal::default();
            self.tells_nothing_more_of_its_pull_requests(&mut change);
        }
        if local.hold.is_stopping() {
            self.goes_on_stopping(&change, &mut local);
        }
        let says_it_waits = self.says_it_waits(&change, &local.hold);
        change.events.extend(says_it_waits.into_iter().flatten());
        change.says_when_blocked = self.process.says_when_blocked();
        change.local = Some(local).filter(|local| self.unsaved.is_some() || *local != self.local);
        change
    }

    fn tells_nothing_more_of_its_pull_requests(&self, change: &mut Change) {
        let (thread, store) = (self.thread, &self.shared.store);
        let its = store.with(|store| store.pull_requests(thread));
        let its = its.unwrap_or_else(|error| {
            meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't read a thread's pull requests");
            vec![]
        });
        for mut its in its {
            let mut newer = change.pull_requests.iter_mut();
            match newer.find(|newer| newer.known.is_the_same_as(&its.known)) {
                Some(newer) => newer.is_told_of_it(),
                None => {
                    its.is_told_of_it();
                    change.pull_requests.push(its);
                }
            }
        }
    }

    pub(super) fn log(&mut self, kind: EventKind) -> Result<()> {
        self.commit(Change {
            events: vec![kind],
            ..Change::default()
        })
    }

    pub(super) fn commit(&mut self, change: Change) -> Result<()> {
        self.write_unsaved()?;
        let change = self.ready(change);
        let (thread, at_ms) = (self.thread, now_ms());
        let store = &self.shared.store;
        let written = store.with(|store| store.commit(thread, at_ms, &change))?;
        self.is_written(written);
        Ok(())
    }

    pub(super) fn record(&mut self, kind: EventKind) {
        self.happened(Change {
            events: vec![kind],
            ..Change::default()
        });
    }

    pub(super) fn keep(&mut self, local: Local) {
        self.happened(Change {
            local: Some(local),
            ..Change::default()
        });
    }

    pub(super) fn tell_what_it_owes(&mut self) {
        let owes = self.shared.store.with(|store| store.owes_news(self.thread));
        if self.unsaved.is_none() && owes.unwrap_or(true) && !self.summary.goes_on_by_itself() {
            let (at_ms, change) = (now_ms(), Change::default());
            self.unsaved = Some(Unsaved { at_ms, change });
            if let Err(error) = self.write_unsaved() {
                self.report(&error);
            }
        }
    }

    pub(super) fn happened(&mut self, change: Change) {
        let change = self.ready(change);
        if self.unsaved.is_none() && change.is_empty() {
            return;
        }
        match &mut self.unsaved {
            Some(unsaved) => unsaved.change.and(change),
            None => {
                let at_ms = now_ms();
                self.unsaved = Some(Unsaved { at_ms, change });
            }
        }
        if let Err(error) = self.write_unsaved() {
            self.report(&error);
        }
    }

    pub(super) fn write_unsaved(&mut self) -> Stored<()> {
        let Some(Unsaved { at_ms, mut change }) = self.unsaved.take() else {
            return Ok(());
        };
        let thread = self.thread;
        let mut written = self.at_all_costs(|store| store.commit(thread, at_ms, &change));
        if let Err(error) = &written
            && !error.may_pass()
        {
            self.report(error);
            change.events.clear();
            change.turn_choice = None;
            if let Some(local) = &mut change.local {
                local.elicitation = self.local.elicitation;
                local.native_form = self.local.native_form;
                local.counted = self.local.counted.clone();
                local.accounting = self.local.accounting.clone();
            }
            written = self.at_all_costs(|store| store.commit(thread, at_ms, &change));
        }
        match written {
            Ok(written) => self.is_written(written),
            Err(error) if error.may_pass() => {
                self.unsaved = Some(Unsaved { at_ms, change });
                return Err(error);
            }
            Err(error) => self.report(&error),
        }
        Ok(())
    }

    fn at_all_costs<T>(&mut self, write: impl Fn(&mut Store) -> Stored<T>) -> Stored<T> {
        let store = &self.shared.store;
        match store.with(|store| write(store)) {
            Err(StoreError::Full) => {
                self.out_of_room = true;
                store.with(|store| store.at_all_costs(write))
            }
            written => written,
        }
    }

    pub(super) async fn stop_if_full(&mut self) {
        if !std::mem::take(&mut self.out_of_room) || self.has_ended() {
            return;
        }
        if !self.summary.as_stored().running && !self.handed.is_empty() {
            self.close_agent(CloseWhen::Always).await;
            self.catch_up().await;
        }
        let is_running = self.summary.as_stored().running;
        let is_on_its_way = !is_running
            && (self.process.is_starting() || self.process.is_running() && !self.handed.is_empty());
        let waiting = self.waiting_items();
        let would_start = waiting.iter().any(|item| item.starts)
            || self.goes_on_for_its_goal(&self.local, &waiting);
        if !is_running && !is_on_its_way && !would_start {
            if self.unsaved.is_none() {
                self.look_soon(false);
            }
            return;
        }
        self.goes_on_without_an_interrupt();
        if is_running || is_on_its_way {
            self.halt_without_interrupt().await;
        }
        let name = self.shared.name.lock().unwrap().clone();
        let error = format!(
            "The disk on {name} is full. Make some room there, then send a message to carry on."
        );
        let mut local = self.next_local();
        local.hold.set(WaitsForYou::NoRoom);
        let mut change = self.clear_background_work(None);
        let (choice, usage) = self.settle_forced_usage(&mut local);
        change.turn_choice = Some(choice);
        change.events.push(failed(&error, usage));
        change.local = Some(local);
        self.happened(change);
        self.out_of_room = false;
    }

    fn is_written(&mut self, written: Written) {
        if let Some(local) = written.local {
            if let Some(run) = &local.run {
                let changed = self
                    .local
                    .run
                    .as_ref()
                    .is_none_or(|before| before.id != run.id || before.acked < run.acked);
                if changed {
                    self.shared.runtime.ack(&run.id, run.acked);
                }
            }
            self.local = local;
        }
        for script_id in self.pending_script_acks.drain(..) {
            self.shared.runtime.ack_script(&script_id);
        }
        self.handed = written.handed;
        let is_all = written.events.is_empty() && self.summary != written.summary;
        self.summary.clone_from(&written.summary);
        if is_all {
            self.show_summary();
        }
        for event in written.events {
            self.has_logged(event);
        }
        self.wake_waiting_saved();
        self.shared.tell(written.told);
    }

    fn show_summary(&self) {
        let (thread, summary) = (self.thread, Box::new(self.summary.clone()));
        match self.shared.store.with(|store| store.target(thread)) {
            Ok(target) => {
                let _ = self.shared.updates.send(Update::Summary {
                    thread,
                    target,
                    summary,
                });
            }
            Err(error) => self.report(&error),
        }
    }

    fn has_logged(&mut self, event: Event) {
        if ends_a_turn(&event.kind)
            || matches!(
                event.kind,
                EventKind::Paused { .. } | EventKind::SignInNeeded { .. }
            )
        {
            self.cancel_calls();
        }
        self.shared.clear_live_on_event(self.thread, &event.kind);
        self.shared.media.were_saved(self.thread, &event.kind);
        match &event.kind {
            EventKind::TurnStarted => {
                self.begin_trace(&[]);
                if self.slot.is_none() {
                    self.slot = Some(self.shared.slots.count());
                    self.waiting = None;
                }
            }
            EventKind::Asked { .. } | EventKind::SecretAsked(_) => {
                self.outlived = !self.summary.as_stored().running;
            }
            EventKind::Archived { .. } => self.forget_secrets(),
            EventKind::TurnFinished { end, goes_on, .. } => {
                self.gives_way_by = None;
                self.goes_now.clear();
                let went_well = *end == TurnEnd::Finished;
                self.native = None;
                if !goes_on && !self.shared.slots.lets_keep(self.gives_way()) {
                    self.slot = None;
                }
                self.look_soon(false);
                self.outlived = self.summary.asks_something();
                if std::mem::take(&mut self.tries_again) && went_well {
                    self.sign_in_works(true);
                }
            }
            EventKind::Paused { cut_off, .. } => {
                self.gives_way_by = None;
                self.slot = None;
                if cut_off.is_some() {
                    self.outlived = self.summary.asks_something();
                }
            }
            EventKind::SignInNeeded { .. } => {
                self.gives_way_by = None;
                self.needs_a_sign_in();
            }
            _ => {}
        }
        self.traced.saw(&event.kind);
        self.shared.trace(self.thread, self.traced.here());
        let (thread, summary) = (self.thread, Box::new(self.summary.clone()));
        match self.shared.store.with(|store| store.target(thread)) {
            Ok(target) => {
                let _ = self.shared.updates.send(Update::Event {
                    thread,
                    target,
                    event,
                    summary,
                });
            }
            Err(error) => self.report(&error),
        }
    }

    fn gives_way(&self) -> bool {
        let is_yours = |item: &meh_thread::QueuedItem| item.starts && item.what.is_from_a_person();
        self.local.wakes > 0 && !self.thread_inbox_items().iter().any(is_yours)
    }

    pub(super) fn report(&self, error: &StoreError) {
        meh_telemetry::report!(error, "gen_ai.conversation.id" = %self.thread, "couldn't write what happened in a thread");
    }
}

pub(super) fn failed(error: &str, usage: UsageTotals) -> EventKind {
    EventKind::turn_finished(
        TurnEnd::Failed {
            error: format_sentence(error),
        },
        usage,
    )
}

pub(super) fn stopped(usage: UsageTotals) -> EventKind {
    EventKind::turn_finished(TurnEnd::Interrupted, usage)
}

pub(super) fn didnt_get(name: &str, why: &str) -> EventKind {
    EventKind::note(format!(
        "The agent didn't get \"{name}\". {}",
        format_sentence(why)
    ))
}

pub(super) fn cut_off_by(by: CutOff, until_ms: u64) -> EventKind {
    EventKind::Paused {
        window: String::new(),
        until_ms,
        auto_resume: true,
        tries_again: false,
        cut_off: Some(by),
    }
}

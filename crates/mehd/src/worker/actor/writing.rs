use super::Actor;
use crate::{
    now_ms,
    store::{Change, Local, Store, StoreError, Written, ends_a_turn},
    worker::{Result, Update},
};
use meh_proto::{
    event::{CutOff, Event, EventKind, TurnEnd, Usage},
    thread::WaitsForYou,
};

type Stored<T> = std::result::Result<T, StoreError>;

pub(super) struct Unsaved {
    at_ms: u64,
    change: Change,
}

impl Unsaved {
    pub(super) fn ends_the_turn(&self) -> bool {
        let pauses = |kind: &EventKind| {
            matches!(
                kind,
                EventKind::Paused { .. } | EventKind::SignInNeeded { .. }
            )
        };
        let mut events = self.change.events.iter();
        events.any(|kind| ends_a_turn(kind) || pauses(kind))
    }
}

impl Actor {
    pub(super) fn next_local(&self) -> Local {
        let unsaved = self.unsaved.as_ref();
        let next = unsaved.and_then(|unsaved| unsaved.change.local.as_ref());
        next.unwrap_or(&self.local).clone()
    }

    fn ready(&self, mut change: Change) -> Change {
        if change.events.iter().any(ends_a_turn) {
            let local = change.local.get_or_insert_with(|| self.next_local());
            local.is_stopping = false;
        }
        if self.unsaved.is_none() && change.local.as_ref() == Some(&self.local) {
            change.local = None;
        }
        change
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
            self.close_agent().await;
            self.catch_up().await;
        }
        let is_running = self.summary.as_stored().running;
        let is_on_its_way = !is_running
            && (self.process.is_starting() || self.process.is_running() && !self.handed.is_empty());
        let would_start = self.waiting_items().iter().any(|item| item.starts);
        if !is_running && !is_on_its_way && !would_start {
            if self.unsaved.is_none() {
                self.look_soon(false);
            }
            return;
        }
        if is_running || is_on_its_way {
            self.halt().await;
        }
        let name = self.shared.name.lock().unwrap().clone();
        let error = format!(
            "The disk on {name} is full. Make some room there, then send a message to carry on."
        );
        let mut local = self.next_local();
        local.hold(WaitsForYou::NoRoom);
        let mut change = self.what_it_leaves(None);
        change.events.push(failed(&error));
        change.local = Some(local);
        self.happened(change);
        self.out_of_room = false;
    }

    fn is_written(&mut self, written: Written) {
        if let Some(local) = written.local {
            self.local = local;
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
        self.shared.tell(written.told);
    }

    fn show_summary(&self) {
        let (thread, summary) = (self.thread, Box::new(self.summary.clone()));
        match self.shared.store.with(|store| store.project(thread)) {
            Ok(project) => {
                let _ = self.shared.updates.send(Update::Summary {
                    thread,
                    project,
                    summary,
                });
            }
            Err(error) => self.report(&error),
        }
    }

    fn has_logged(&mut self, event: Event) {
        match &event.kind {
            EventKind::TurnStarted => {
                self.begin_trace(&[]);
                if self.slot.is_none() {
                    self.slot = self.shared.slots.take(true);
                    if self.slot.is_some() {
                        self.waiting = None;
                    }
                }
            }
            EventKind::Asked { .. } => self.outlived = false,
            EventKind::TurnFinished { end, .. } => {
                let went_well = *end == TurnEnd::Finished;
                self.native = None;
                if !self.shared.slots.lets_keep() {
                    self.slot = None;
                }
                self.look_soon(false);
                self.outlived = self.summary.question.is_some();
                if std::mem::take(&mut self.tries_again) && went_well {
                    self.sign_in_works(true);
                }
            }
            EventKind::Paused { cut_off, .. } => {
                self.slot = None;
                if cut_off.is_some() {
                    self.outlived = self.summary.question.is_some();
                }
            }
            EventKind::SignInNeeded { .. } => {
                let profile = self.summary.profile;
                self.shared.signed_out.lock().unwrap().insert(profile);
                self.sign_in_works(false);
            }
            EventKind::Note {
                waits_for_you: true,
                ..
            } => self.alert_that_it_waits(),
            _ => {}
        }
        self.traced.saw(&event.kind);
        self.shared.trace(self.thread, self.traced.here());
        let (thread, summary) = (self.thread, Box::new(self.summary.clone()));
        match self.shared.store.with(|store| store.project(thread)) {
            Ok(project) => {
                let _ = self.shared.updates.send(Update::Event {
                    thread,
                    project,
                    event,
                    summary,
                });
            }
            Err(error) => self.report(&error),
        }
    }

    pub(super) fn sign_in_works(&self, works: bool) {
        let profile = self.summary.profile;
        let update = Update::SignIn { profile, works };
        let _ = self.shared.updates.send(update);
    }

    fn alert_that_it_waits(&self) {
        let thread = self.thread;
        let text = self.summary.unread_because.clone().unwrap_or_default();
        let _ = self
            .shared
            .updates
            .send(Update::WaitsForYou { thread, text });
    }

    pub(super) fn report(&self, error: &StoreError) {
        meh_telemetry::report!(error, "gen_ai.conversation.id" = %self.thread, "couldn't write what happened in a thread");
    }
}

fn sentence(error: &str) -> String {
    let mut letters = error.chars();
    let first = letters.next().map(|first| first.to_ascii_uppercase());
    let end = error.ends_with(char::is_alphanumeric).then_some('.');
    first.into_iter().chain(letters).chain(end).collect()
}

pub(super) fn failed(error: &str) -> EventKind {
    EventKind::TurnFinished {
        end: TurnEnd::Failed {
            error: sentence(error),
        },
        usage: Usage::default().into(),
    }
}

pub(super) fn stopped() -> EventKind {
    EventKind::TurnFinished {
        end: TurnEnd::Interrupted,
        usage: Usage::default().into(),
    }
}

pub(super) fn didnt_get(name: &str, why: &str) -> EventKind {
    EventKind::note(format!(
        "The agent didn't get \"{name}\". {}",
        sentence(why)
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

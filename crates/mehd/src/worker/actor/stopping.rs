use super::{
    Actor,
    writing::{ends_the_turn, stopped},
};
use crate::{
    store::{
        Change, Local, Store,
        inbox::{GO_ON, Item, ItemChange},
    },
    worker::{Result, WorkerError},
};
use meh_proto::{
    event::{Archived, EventKind},
    thread::WaitsForYou,
};
use meh_thread::{Hold, now_waits_for_you};

impl Actor {
    pub(super) async fn interrupt(&mut self, why: WaitsForYou) -> Result<()> {
        if self.is_running() && self.would_begin_what_it_hasnt_read() {
            self.catch_up().await;
        }
        let (is_running, is_in_use) = (self.is_running(), self.process.is_in_use());
        let is_starting = self.process.is_starting();
        let is_about_to = is_running || is_starting || self.summary.as_stored().due;
        let runs_beside = !is_running && !self.summary.background.is_empty();
        if !is_about_to && !runs_beside {
            return Err(WorkerError::NotRunning);
        }
        let before = self.next_local();
        if is_running {
            let mut local = before.clone();
            let had_begun = is_in_use || self.was_told();
            local.hold.stop(why, had_begun, &self.known_items());
            self.keep(local);
        }
        if is_running && is_in_use && !self.would_begin_what_it_hasnt_read() {
            let interrupted = match self.process.agent() {
                Some(agent) => agent.interrupt().await.map_err(WorkerError::Agent),
                None => Err(WorkerError::NotRunning),
            };
            if interrupted.is_err() {
                self.keep(before);
            }
            return interrupted;
        }
        if !is_running {
            self.close_agent().await;
            self.catch_up().await;
        }
        let is_about_to = is_starting || self.summary.as_stored().due || self.is_running();
        self.end(!is_in_use || runs_beside).await;
        let mut local = self.next_local();
        if !is_running {
            local.hold.stop(why, self.was_told(), &self.known_items());
        }
        let mut change = self.what_it_leaves(Some("Stopped this in the background"));
        if is_about_to {
            change.and(self.ends_with(&local.hold));
        }
        change.local = Some(local);
        self.happened(change);
        self.look_soon(false);
        Ok(())
    }

    pub(super) fn was_told(&self) -> bool {
        !self.handed.is_empty() || self.next_local().just_heard.is_some()
    }

    fn would_begin_what_it_hasnt_read(&self) -> bool {
        let agent = self.process.agent();
        self.unread().is_some() && agent.is_some_and(|agent| agent.may_begin_what_it_hasnt_read())
    }

    pub(super) fn ends_with(&self, hold: &Hold) -> Change {
        let archives = hold.archives().map(|why| EventKind::Archived { why });
        let ends_a_turn = archives.is_none() || self.summary.as_stored().running;
        let ends = ends_a_turn.then(stopped).into_iter();
        Change {
            events: ends.chain(archives).collect(),
            items: vec![ItemChange::WithdrawAll(GO_ON)],
            ..Change::default()
        }
    }

    pub(super) async fn archive(&mut self, why: Archived) -> Result<()> {
        let restores = self.restores.drain(..);
        restores.for_each(|done| drop(done.send(Ok(()))));
        if self.summary.archived.is_some() {
            return Ok(());
        }
        let mut local = self.next_local();
        local.hold.archive(why);
        let was_running = self.summary.as_stored().running;
        if was_running {
            self.commit(Change {
                local: Some(local.clone()),
                ..Change::default()
            })?;
        }
        self.halt().await;
        let mut change = self.what_it_leaves(None);
        change.and(self.ends_with(&local.hold));
        change.local = Some(local);
        if !was_running {
            return self.commit(change);
        }
        self.happened(change);
        Ok(())
    }

    pub(super) async fn halt(&mut self) {
        self.end(true).await;
    }

    async fn end(&mut self, all: bool) {
        let would_begin = self.would_begin_what_it_hasnt_read();
        let interrupts = self.summary.as_stored().running && !would_begin;
        self.setup = None;
        self.native = None;
        (self.waiting, self.starts_anyway) = (None, false);
        self.process.end(self.thread, interrupts, all).await;
        self.slot = None;
    }

    pub(super) fn goes_on_stopping(&self, change: &Change, local: &mut Local) {
        let mut in_doubt: Vec<_> = self.handed.iter().chain(&local.just_heard).collect();
        let mut waiting = self.waiting_items();
        for item in &change.items {
            let (ItemChange::Heard(handover) | ItemChange::ComeBack { handover, .. }) = item else {
                continue;
            };
            in_doubt.retain(|it| *it != handover);
            if matches!(item, ItemChange::ComeBack { .. }) {
                let told = |store: &mut Store| store.told_in(self.thread, handover);
                let told = self.shared.store.with(told).unwrap_or_default();
                let began_it = local.began_with.as_ref() == Some(handover);
                if began_it || self.unread() != Some(handover) {
                    local.hold.stays(told.iter().map(|item| item.id.clone()));
                }
                waiting.extend(told);
            }
        }
        if in_doubt.is_empty() && (!self.is_running() || ends_the_turn(change)) {
            local.hold.is_over(&self.known_as(&waiting));
        }
    }

    pub(super) fn hold(&mut self, why: WaitsForYou, items: &[Item]) {
        let news = items.iter().filter(|item| item.starts);
        let news = news.filter_map(|item| item.body.for_the_person());
        let senders = items.iter().filter_map(|item| item.body.sender());
        let says_it_waits = now_waits_for_you(why, news, senders);
        let mut local = self.next_local();
        local.hold.set(why);
        self.happened(Change {
            events: says_it_waits.into(),
            local: Some(local),
            ..Change::default()
        });
        if self.local.hold.why().is_some() {
            self.look_soon(false);
        }
    }

    pub(super) fn says_it_waits(&self, change: &Change, hold: &Hold) -> Option<[EventKind; 2]> {
        let news = change.items.iter().filter_map(|item| match item {
            ItemChange::Put { item, .. } if item.starts => item.body.for_the_person(),
            _ => None,
        });
        let messages = change.events.iter().filter_map(|kind| match kind {
            EventKind::UserMessage { device, from, .. } => Some((device, from)),
            _ => None,
        });
        let is_open = self.summary.archived.is_none() || messages.clone().next().is_some();
        let from_threads = messages.filter(|(device, _)| device.is_none());
        let is_any = news.clone().next().is_some() || from_threads.clone().next().is_some();
        let why = hold.why().filter(|_| is_open && is_any)?;
        let senders = from_threads.filter_map(|(_, from)| from.as_ref());
        Some(now_waits_for_you(why, news, senders))
    }
}

use super::{
    Actor,
    event_commit::{ends_the_turn, stopped},
    process::ClosingAction,
};
use crate::{
    runner::{CloseWhen, InterruptOutcome},
    store::{
        Change, Local, StoreError,
        inbox::{GO_ON, GOAL, Item, ItemChange},
    },
    worker::{Result, WorkerError},
};
use meh_daemon_common::thread_validation::ThreadValidationError;
use meh_link::api::ThreadCommand;
use meh_proto::{
    event::{Archived, EventKind, NotePermission, Sender},
    formatting,
    thread::{PersistedFlags, WaitsForYou},
};
use meh_thread::{ArchiveBlocker, Hold, archive_blocker, now_waits_for_you};

impl Actor {
    pub(super) async fn stop(&mut self, why: WaitsForYou) -> Result<()> {
        if self.is_running() && self.first_unread_handover().is_some() {
            self.catch_up().await;
        }
        let (is_running, is_in_use) = (self.is_running(), self.process.is_in_use());
        let is_closing = self.process.is_closing();
        let is_starting = self.process.is_starting();
        let is_stopped_already = self.summary.as_stored().due && self.local.hold.is_stopping();
        if !is_running && is_stopped_already {
            return Ok(());
        }
        let closing_has_work = is_closing
            && (self.summary.as_stored().due
                || !self.summary.background.is_empty()
                || self
                    .pending_inbox_items()
                    .is_ok_and(|items| items.iter().any(|item| item.starts)));
        let is_about_to =
            is_running || is_starting || self.summary.as_stored().due || closing_has_work;
        let runs_beside = !is_running && !self.summary.background.is_empty();
        if why == WaitsForYou::AgentOff {
            self.wont_go_on_by_itself()?;
            self.drop_what_it_planned().await;
        }
        if !is_about_to && !runs_beside {
            return self.stop_what_it_left(None).await;
        }
        let (mut before, gave_way_by) = (self.next_local(), self.gives_way_by);
        let mut read = vec![];
        if is_running {
            let mut local = before.clone();
            read = self.stops_for(why, &mut local);
            self.keep(local);
        }
        if is_running && is_in_use && !is_closing {
            self.cancel_forms();
            before.elicitation = None;
            match self
                .process
                .interrupt(self.first_unread_handover().is_some())
                .await
            {
                InterruptOutcome::Interrupted => {
                    self.happened(Change {
                        items: read,
                        ..Change::default()
                    });
                    self.stops_the_rest = true;
                    return Ok(());
                }
                InterruptOutcome::MustEnd => {}
                InterruptOutcome::Failed(_) if why == WaitsForYou::AgentOff => {}
                InterruptOutcome::NotRunning => {
                    self.gives_way_by = gave_way_by;
                    self.keep(before);
                    return Err(WorkerError::NotRunning);
                }
                InterruptOutcome::Failed(error) => {
                    self.gives_way_by = gave_way_by;
                    self.keep(before);
                    return Err(WorkerError::Agent(error));
                }
            }
        }
        if !is_running {
            self.close_agent(CloseWhen::Always).await;
            self.catch_up().await;
        }
        let is_about_to = is_starting
            || self.summary.as_stored().due
            || self.is_running()
            || (self.process.is_closing() && !self.summary.background.is_empty());
        self.end(!is_in_use || runs_beside).await;
        let mut local = self.next_local();
        let mut change = self.clear_background_work(Some("Stopped this in the background"));
        if !is_running {
            read = self.stops_for(why, &mut local);
        }
        change.items.extend(read);
        if is_about_to {
            change.and(self.ends_with(&mut local, None));
        }
        change.local = Some(local);
        self.happened(change);
        self.stops_the_rest = true;
        self.look_soon(false);
        Ok(())
    }

    fn stops_for(&mut self, why: WaitsForYou, local: &mut Local) -> Vec<ItemChange> {
        let waiting = self.thread_inbox_items();
        local.hold.stop(why, &waiting);
        let paused = self.to_thread_items(&self.paused_items());
        local.hold.stays(paused.into_iter().map(|item| item.id));
        let handed = self
            .handed
            .iter()
            .chain(&local.just_heard)
            .flat_map(|it| self.told_in(it));
        local.hold.stays(handed.map(|item| item.id));
        self.drops_its_interrupt(local)
    }

    pub(super) fn is_stopped_by_its_agent(&self) -> bool {
        self.shared.agent_is_off(self.summary.profile)
            || self.local.hold.why() == Some(WaitsForYou::AgentOff)
    }

    fn wont_go_on_by_itself(&mut self) -> Result<()> {
        let asked = ThreadCommand::DontResume { until_ms: None };
        if let Some(wont) = asked.changes(&self.summary) {
            self.log(wont)?;
        }
        let its = &self.summary;
        let has_plans = !its.waits.is_empty()
            || !its.wake_ups.is_empty()
            || its.sign_in.is_some()
            || its.goal.is_some();
        if has_plans && !self.is_running() {
            self.hold(WaitsForYou::AgentOff, &[]);
            self.look_soon(false);
        }
        Ok(())
    }

    pub(super) async fn stop_the_rest(&mut self) {
        let hold = self.next_local().hold;
        if hold.is_stopping() || !std::mem::take(&mut self.stops_the_rest) {
            return;
        }
        let what_you_wrote_goes_next = hold.why().is_none();
        if self.is_running() || what_you_wrote_goes_next {
            return;
        }
        if !self.summary.background.is_empty() {
            self.close_agent(CloseWhen::Always).await;
            self.catch_up().await;
            self.end(false).await;
            self.happened(self.clear_background_work(Some("Stopped this in the background")));
        }
        let _ = self.stop_what_it_left(None).await;
    }

    pub(super) async fn stop_what_it_left(&mut self, only: Option<String>) -> Result<()> {
        let stopped = self
            .shared
            .runtime
            .stop_leftover_processes(self.thread, only)
            .await;
        let stopped = stopped.map_err(WorkerError::Agent)?;
        if stopped.is_empty() {
            return Err(WorkerError::NotRunning);
        }
        let text = format!(
            "Stopped what it left running: {}.",
            formatting::all(&stopped)
        );
        self.record(EventKind::note(text));
        Ok(())
    }

    pub(super) fn was_told(&self) -> bool {
        !self.handed.is_empty() || !self.next_local().just_heard.is_empty()
    }

    pub(super) fn ends_with(&mut self, local: &mut Local, by: Option<Sender>) -> Change {
        let archives = local.hold.archives();
        let PersistedFlags {
            running, goes_on, ..
        } = self.summary.as_stored();
        let ends_a_turn = archives.is_none() || running || goes_on;
        let mut change = Change {
            items: vec![ItemChange::WithdrawAll(GO_ON)],
            ..Change::default()
        };
        change
            .items
            .extend(archives.is_some().then_some(ItemChange::WithdrawAll(GOAL)));
        if ends_a_turn {
            let (choice, usage) = self.settle_forced_usage(local);
            change.turn_choice = Some(choice);
            change.events.push(stopped(usage));
        }
        change
            .events
            .extend(archives.map(|why| EventKind::Archived { why, by }));
        change
    }

    pub(super) async fn archive_as_thread(&mut self, from: Sender) -> Result<()> {
        if self.summary.archived.is_some() {
            return Ok(());
        }
        if let Some(why) = self.archive_blocker()? {
            return Err(ThreadValidationError::StaysOpen(why).into());
        }
        if !self.close_idle_agent().await
            && (!self.process.is_closing() || !self.wait_until_closed().await)
        {
            return Err(ThreadValidationError::StaysOpen(ArchiveBlocker::Works).into());
        }
        if self.process.is_running() {
            return Err(ThreadValidationError::StaysOpen(ArchiveBlocker::Works).into());
        }
        if let Some(why) = self.archive_blocker()? {
            return Err(ThreadValidationError::StaysOpen(why).into());
        }
        self.archive(Archived::ByThread, Some(from)).await
    }

    fn archive_blocker(&self) -> Result<Option<ArchiveBlocker>> {
        if let Some(why) = archive_blocker(&self.summary) {
            return Ok(Some(why));
        }
        let local = self.next_local();
        if self.is_running() || self.process.is_starting() || local.hold.is_stopping() {
            return Ok(Some(ArchiveBlocker::Works));
        }
        let is_held = local.hold.why().is_some_and(WaitsForYou::needs_a_person);
        if is_held || self.is_asking() {
            return Ok(Some(ArchiveBlocker::NeedsThePerson));
        }
        let waiting = self.pending_inbox_items()?;
        let thread = self.thread;
        let (holds_any, below, is_reopened) = self.shared.store.with(|store| {
            Ok::<_, StoreError>((
                store.holds_any(thread)?,
                store.reads().just_below(&[thread])?,
                store.a_person_reopened(thread)?,
            ))
        })?;
        let has_more = holds_any || waiting.iter().any(|item| item.starts);
        let whys = [
            (is_reopened, ArchiveBlocker::Restored),
            (has_more, ArchiveBlocker::HasMore),
            (
                below.iter().any(|its| its.is_open),
                ArchiveBlocker::HasOpenBelow,
            ),
            (!self.is_next_step_idle(), ArchiveBlocker::Works),
        ];
        let mut whys = whys.into_iter().filter(|(is_so, _)| *is_so);
        Ok(whys.next().map(|(_, why)| why))
    }

    pub(super) async fn archive(&mut self, why: Archived, by: Option<Sender>) -> Result<()> {
        let restores = self.restores.drain(..);
        restores.for_each(|done| drop(done.send(Ok(()))));
        if self.summary.archived.is_some() {
            return Ok(());
        }
        let mut local = self.next_local();
        local.hold.archive(why);
        let items = self.drops_its_interrupt(&mut local);
        let was_running = self.summary.as_stored().running;
        if was_running {
            self.commit(Change {
                items,
                local: Some(local.clone()),
                ..Change::default()
            })?;
        }
        self.halt_without_interrupt().await;
        let mut change = self.clear_background_work(None);
        change.and(self.ends_with(&mut local, by));
        change.local = Some(local);
        if !was_running {
            return self.commit(change);
        }
        self.happened(change);
        Ok(())
    }

    pub(super) async fn halt(&mut self) {
        self.end_with(true, true).await;
    }

    pub(super) async fn halt_without_interrupt(&mut self) {
        self.end_with(true, false).await;
    }

    pub(super) async fn end(&mut self, all: bool) {
        self.end_with(all, true).await;
    }

    async fn end_with(&mut self, all: bool, may_interrupt: bool) {
        self.cancel_calls();
        let has_unread = self.first_unread_handover().is_some();
        let interrupt_if_read = may_interrupt && self.summary.as_stored().running;
        self.setup = None;
        self.native = None;
        self.waiting = None;
        let action = ClosingAction::End {
            interrupt_if_read: interrupt_if_read && self.process.is_in_use(),
            has_unread,
            stop_all: all,
        };
        let result = self
            .process
            .end(
                &*self.shared.runtime,
                self.thread,
                interrupt_if_read,
                has_unread,
                all,
            )
            .await;
        if let Some(result) = result {
            let _ = self.handle_process_close(result, action).await;
        }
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
                let told = self.told_in(handover);
                local.hold.stays(told.iter().map(|item| item.id.clone()));
                waiting.extend(told);
            }
        }
        if in_doubt.is_empty() && (!self.is_running() || ends_the_turn(change)) {
            local.hold.is_over(&self.to_thread_items(&waiting));
        }
    }

    pub(super) fn hold(&mut self, why: WaitsForYou, items: &[Item]) {
        let news = items.iter().filter(|item| item.starts);
        let news = news.filter_map(|item| item.body.user_summary());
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

    pub(super) async fn drop_what_it_planned(&mut self) {
        let is_held = self
            .local
            .hold
            .why()
            .is_some_and(|why| why.drops_its_plans());
        let is_at_it = self.is_running() || self.summary.waits_for_its_background();
        if !is_held || is_at_it || self.summary.wake_ups.is_empty() {
            return;
        }
        self.close_agent(CloseWhen::Always).await;
        self.catch_up().await;
        if self.is_running() {
            return;
        }
        self.end(false).await;
        self.happened(self.clear_background_work(Some("Stopped this in the background")));
    }

    pub(super) fn says_it_waits(&self, change: &Change, hold: &Hold) -> Option<[EventKind; 2]> {
        let news = change.items.iter().filter_map(|item| match item {
            ItemChange::Put { item, .. } if item.starts => item.body.user_summary(),
            _ => None,
        });
        let outcomes = change.events.iter().filter_map(|kind| match kind {
            EventKind::Note {
                text,
                permission: Some(NotePermission { end: Some(_), .. }),
                ..
            } => Some(text.as_str()),
            _ => None,
        });
        let news = news.chain(outcomes);
        let messages = change.events.iter().filter_map(|kind| match kind {
            EventKind::UserMessage { device, from, .. } => Some((device.is_none(), from)),
            EventKind::Answered { from, .. } => Some((from.is_some(), from)),
            _ => None,
        });
        let is_open = self.summary.archived.is_none() || messages.clone().next().is_some();
        let from_threads = messages.filter(|(is_from_a_thread, _)| *is_from_a_thread);
        let is_any = news.clone().next().is_some() || from_threads.clone().next().is_some();
        let why = hold.why().filter(|_| is_open && is_any)?;
        let senders = from_threads.filter_map(|(_, from)| from.as_ref());
        Some(now_waits_for_you(why, news, senders))
    }
}

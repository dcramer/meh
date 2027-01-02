use super::{Actor, event_commit::stopped};
use crate::{
    now_ms,
    store::{
        Local, StoreError,
        inbox::{Item, may_be_in_a_session},
    },
};
use meh_thread::{Account, DeliveryState, NextStep, RunnerState, ThreadInput, decide};

type PendingInbox = Result<Vec<Item>, StoreError>;

impl Actor {
    pub(super) async fn advance(&mut self, between: bool) {
        self.detach_exited_agent();
        self.forget_an_interrupt_thats_over();
        if self.tries_the_newer_sign_in() {
            return;
        }
        let sign_in = self.newest_sign_in();
        let waiting = self.pending_inbox_items();
        let events = waiting.as_deref().unwrap_or_default();
        self.events_held_until_ms = self.holds_events_until(events);
        let thread = self.thread_snapshot(&waiting, &self.local, between);
        if self.shows_what_it_held_back(&thread) {
            return self.look_soon(between);
        }
        let all = waiting.unwrap_or_default();
        let these = |ids: Vec<String>| {
            let its = all.into_iter().filter(|item| ids.contains(&item.id));
            its.collect::<Vec<_>>()
        };
        match decide(&thread) {
            NextStep::Wait => {}
            NextStep::Rest => self.release_slot().await,
            NextStep::AskItsSession => self.probe_session(),
            NextStep::AskToSignIn => {
                self.tried_sign_in = sign_in;
                self.start_unheard();
            }
            NextStep::LineUp => self.acquire_or_queue_slot(),
            NextStep::Start {
                items,
                counts,
                for_its_goal,
            } => {
                let mut items = these(items);
                items.extend(self.starts_for_its_goal().filter(|_| for_its_goal));
                self.start(items, counts).await;
            }
            NextStep::Steer { items } => self.steer(these(items)).await,
            NextStep::Interrupt => self.interrupts_its_turn().await,
            NextStep::EndTurn => {
                self.release_slot().await;
                let mut local = self.next_local();
                let (choice, usage) = self.settle_forced_usage(&mut local);
                self.happened(crate::store::Change {
                    events: vec![stopped(usage)],
                    local: Some(local),
                    turn_choice: Some(choice),
                    ..Default::default()
                });
            }
            NextStep::Hold { why, items } => {
                self.hold(why, &these(items));
                self.drop_what_it_planned().await;
            }
        }
    }

    pub(super) fn is_next_step_idle(&self) -> bool {
        decide(&self.thread_snapshot(&self.pending_inbox_items(), &self.local, false))
            == NextStep::Rest
    }

    pub(super) fn pending_inbox_items(&self) -> PendingInbox {
        let mut waiting = self.shared.store.with(|store| store.waiting(self.thread))?;
        if !self.shared.fixes_itself() {
            for item in &mut waiting {
                item.starts &= !item.unheard().is_some_and(|it| it.is_a_try());
            }
        }
        let now_ms = now_ms();
        for item in &mut waiting {
            item.starts &= item.may_wake(&self.local, now_ms);
        }
        Ok(waiting)
    }

    pub(super) fn thread_inbox_items(&self) -> Vec<meh_thread::QueuedItem> {
        self.to_thread_items(&self.waiting_items())
    }

    pub(super) fn to_thread_items(&self, items: &[Item]) -> Vec<meh_thread::QueuedItem> {
        let waits = &self.summary.waits;
        items.iter().map(|item| item.known(waits)).collect()
    }

    pub(super) fn thread_snapshot(
        &self,
        waiting: &PendingInbox,
        local: &Local,
        between: bool,
    ) -> ThreadInput {
        let waits = waiting.as_deref().unwrap_or_default();
        ThreadInput {
            state: self.thread_state(between),
            is_behind: self.is_quitting
                || self.unsaved.is_some()
                || self.has_to_save_first
                || self.out_of_room
                || self.reconciling()
                || self.process.has_exited()
                || waiting.is_err(),
            told: self.delivery_status(),
            waiting: self.to_thread_items(waits),
            waits_for_you: local.hold.why(),
            interrupts: local.interrupt.is_some(),
            next_turn_is_free: local.hold.next_turn_is_free,
            goes_on_for_its_goal: self.goes_on_for_its_goal(local, waits),
            has_session: local.session.is_some(),
            has_place: self.slot.is_some(),
            account: self.account_status(),
            is_agent_off: self.shared.agent_is_off(self.summary.profile),
            asks_a_person: local.holds_a_question() || self.summary.asks_something(),
        }
    }

    fn thread_state(&self, between: bool) -> RunnerState {
        let summary = &self.summary;
        if summary.archived.is_some() {
            return RunnerState::Archived;
        }
        if summary.pause().is_some() {
            return RunnerState::Paused;
        }
        if summary.sign_in.is_some() {
            return RunnerState::SignedOut;
        }
        if self.unpacking.is_some() {
            return RunnerState::Preparing;
        }
        let in_a_turn = summary.as_stored().running;
        if self.process.is_starting() {
            return RunnerState::Starting { in_a_turn };
        }
        if !in_a_turn {
            let is_in_line = self.waiting.is_some();
            return if is_in_line {
                RunnerState::InLine
            } else {
                RunnerState::Resting
            };
        }
        if self.setup.is_some() {
            return RunnerState::Preparing;
        }
        let Some(can) = self.process.can().filter(|_| self.process.is_in_use()) else {
            return RunnerState::Prepared;
        };
        if self.local.hold.is_stopping() {
            return RunnerState::Stopping;
        }
        if self.gives_way_by.is_some() {
            return RunnerState::Interrupting;
        }
        let takes_more = can.steer && (between || can.steers_at_once);
        RunnerState::Working { takes_more }
    }

    fn delivery_status(&self) -> DeliveryState {
        if !self.needs_session_probe() {
            return if self.first_unread_handover().is_some() {
                DeliveryState::Unread
            } else {
                DeliveryState::Heard
            };
        }
        if self.session_probe.is_some() {
            return DeliveryState::Asked;
        }
        let mut told = self.handed.iter().chain(&self.local.just_heard);
        let can_be_asked =
            self.local.session.is_some() && told.any(|handover| may_be_in_a_session(handover));
        DeliveryState::InDoubt { can_be_asked }
    }

    fn account_status(&self) -> Account {
        if !self.account_is_ready() {
            return Account::Unknown;
        }
        if self.shared.catalog.is_ready(self.summary.profile) {
            Account::Ready
        } else {
            Account::SignedOut
        }
    }

    fn detach_exited_agent(&mut self) {
        let is_behind = self.is_quitting || self.unsaved.is_some() || self.out_of_room;
        if is_behind || self.is_paused_or_signed_out() || !self.process.has_exited() {
            return;
        }
        if self.process.fresh().is_some() {
            return self.handle_startup_exit(None);
        }
        if !self.summary.as_stored().running && !self.process.has_said_more() {
            self.detach_agent();
            self.look_soon(false);
        }
    }

    async fn release_slot(&mut self) {
        let is_starting = self.process.is_starting();
        if is_starting || self.slot.is_some() {
            self.traced.leave();
        }
        if is_starting {
            self.halt().await;
        }
        (self.slot, self.waiting) = (None, None);
    }
}

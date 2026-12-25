use super::{Actor, writing::stopped};
use crate::store::{
    Change, Local, StoreError,
    inbox::{Item, may_be_in_a_session},
};
use meh_thread::{Account, Next, State, Thread, Told, next};

type Waiting = Result<Vec<Item>, StoreError>;

impl Actor {
    pub(super) async fn do_whats_next(&mut self, between: bool) {
        self.leave_an_agent_that_exited();
        self.forget_an_interrupt_thats_over();
        if self.tries_the_newer_sign_in() {
            return;
        }
        let sign_in = self.newest_sign_in();
        let waiting = self.waiting();
        let thread = self.known(&waiting, &self.local, between);
        if self.shows_what_it_held_back(&thread) {
            return self.look_soon(between);
        }
        let all = waiting.unwrap_or_default();
        let these = |ids: Vec<String>| {
            let its = all.into_iter().filter(|item| ids.contains(&item.id));
            its.collect::<Vec<_>>()
        };
        match next(&thread) {
            Next::Wait => {}
            Next::Rest => self.give_up_its_place().await,
            Next::AskItsSession => self.ask_its_session(),
            Next::AskToSignIn => {
                self.tried_sign_in = sign_in;
                self.start_unheard();
            }
            Next::LineUp => self.line_up(),
            Next::Start {
                items,
                counts,
                for_its_goal,
            } => {
                let mut items = these(items);
                items.extend(self.starts_for_its_goal().filter(|_| for_its_goal));
                self.start(items, counts).await;
            }
            Next::Steer { items } => self.steer(these(items)).await,
            Next::Interrupt => self.interrupts_its_turn().await,
            Next::EndTurn => {
                self.give_up_its_place().await;
                self.record(stopped());
            }
            Next::Hold { why, items } => {
                self.hold(why, &these(items));
                self.drop_what_it_planned().await;
            }
        }
    }

    pub(super) fn would_rest(&self) -> bool {
        next(&self.known(&self.waiting(), &self.local, false)) == Next::Rest
    }

    pub(super) fn waiting(&self) -> Waiting {
        let mut waiting = self.shared.store.with(|store| store.waiting(self.thread))?;
        if !self.shared.fixes_itself() {
            for item in &mut waiting {
                item.starts &= !item.unheard().is_some_and(|it| it.is_a_try());
            }
        }
        Ok(waiting)
    }

    pub(super) fn known_items(&self) -> Vec<meh_thread::Item> {
        self.known_as(&self.waiting_items())
    }

    pub(super) fn known_as(&self, items: &[Item]) -> Vec<meh_thread::Item> {
        let waits = &self.summary.waits;
        items.iter().map(|item| item.known(waits)).collect()
    }

    pub(super) fn known(&self, waiting: &Waiting, local: &Local, between: bool) -> Thread {
        let waits = waiting.as_deref().unwrap_or_default();
        Thread {
            state: self.state(between),
            is_behind: self.is_quitting
                || self.unsaved.is_some()
                || self.has_to_save_first
                || self.out_of_room
                || self.reconciling()
                || self.process.has_exited()
                || waiting.is_err(),
            told: self.told(),
            waiting: self.known_as(waits),
            waits_for_you: local.hold.why(),
            interrupts: local.interrupt.is_some(),
            next_turn_is_free: local.hold.next_turn_is_free,
            goes_on_for_its_goal: self.goes_on_for_its_goal(local, waits),
            has_session: local.session.is_some(),
            has_place: self.slot.is_some(),
            account: self.account(),
            is_agent_off: self.shared.agent_is_off(self.summary.profile),
        }
    }

    fn state(&self, between: bool) -> State {
        let summary = &self.summary;
        if summary.archived.is_some() {
            return State::Archived;
        }
        if summary.pause().is_some() {
            return State::Paused;
        }
        if summary.sign_in.is_some() {
            return State::SignedOut;
        }
        if self.unpacking.is_some() {
            return State::Preparing;
        }
        let in_a_turn = summary.as_stored().running;
        if self.process.is_starting() {
            return State::Starting { in_a_turn };
        }
        if !in_a_turn {
            let is_in_line = self.waiting.is_some();
            return if is_in_line {
                State::InLine
            } else {
                State::Resting
            };
        }
        if self.setup.is_some() {
            return State::Preparing;
        }
        let Some(can) = self.process.can().filter(|_| self.process.is_in_use()) else {
            return State::Prepared;
        };
        if self.local.hold.is_stopping() {
            return State::Stopping;
        }
        if self.gives_way_by.is_some() {
            return State::Interrupting;
        }
        let takes_more = can.steer && (between || can.steers_at_once);
        State::Working { takes_more }
    }

    fn told(&self) -> Told {
        if !self.is_in_doubt() {
            return if self.unread().is_some() {
                Told::Unread
            } else {
                Told::Heard
            };
        }
        if self.asking.is_some() {
            return Told::Asked;
        }
        let mut told = self.handed.iter().chain(&self.local.just_heard);
        let can_be_asked =
            self.local.session.is_some() && told.any(|handover| may_be_in_a_session(handover));
        Told::InDoubt { can_be_asked }
    }

    fn account(&self) -> Account {
        if !self.account_is_ready() {
            return Account::Unknown;
        }
        if self.shared.catalog.is_ready(self.summary.profile) {
            Account::Ready
        } else {
            Account::SignedOut
        }
    }

    fn leave_an_agent_that_exited(&mut self) {
        let is_behind = self.is_quitting || self.unsaved.is_some() || self.out_of_room;
        if is_behind || self.is_put_off() || !self.process.has_exited() {
            return;
        }
        if self.process.fresh().is_some() {
            return self.died_before_it_was_told(None);
        }
        if !self.summary.as_stored().running && !self.process.has_said_more() {
            self.leave_agent(Change::default());
        }
    }

    async fn give_up_its_place(&mut self) {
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

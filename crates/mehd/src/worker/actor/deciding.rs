use super::{Actor, writing::stopped};
use crate::store::{
    Change, Local, StoreError,
    inbox::{Body, Item, may_be_in_a_session},
};
use meh_proto::thread::Summary;
use meh_thread::{Account, Next, State, Thread, Told, What, next};

type Waiting = Result<Vec<Item>, StoreError>;

fn what(item: &Item, summary: &Summary) -> What {
    match &item.body {
        Body::Message { from_a_person, .. } => What::Message {
            from_a_person: *from_a_person,
        },
        Body::Answer { .. } => What::Answer,
        Body::Note { answers, .. } if !answers.is_empty() => What::Answer,
        Body::Over { finished, .. } => What::Subthread {
            is_shown: item.event.is_some(),
            is_awaited: summary
                .waits
                .iter()
                .any(|wait| wait.is_for(finished.thread)),
        },
        Body::GoOn { .. } => What::GoOn,
        Body::Lost { .. } => What::Lost,
        Body::Past { .. } => What::Past,
        Body::WaitOver { .. }
        | Body::WaitCancelled { .. }
        | Body::PullRequest { .. }
        | Body::Setup { .. }
        | Body::Emptied
        | Body::App { .. }
        | Body::Note { .. } => What::News,
    }
}

impl Actor {
    pub(super) async fn do_whats_next(&mut self, between: bool) {
        self.leave_an_agent_that_exited();
        if self.tries_the_newer_sign_in() {
            return;
        }
        let sign_in = self.newest_sign_in();
        let waiting = self.waiting();
        let thread = self.known(&waiting, &self.local, between);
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
            Next::Start { items, counts } => self.start(these(items), counts).await,
            Next::Steer { items } => self.steer(these(items)).await,
            Next::EndTurn => {
                self.give_up_its_place().await;
                self.record(stopped());
            }
            Next::Hold { why, items } => self.hold(why, &these(items)),
        }
    }

    pub(super) fn would_rest(&self) -> bool {
        next(&self.known(&self.waiting(), &self.local, false)) == Next::Rest
    }

    pub(super) fn is_out_of_turns_with_a_threads_message(&self, local: &Local) -> bool {
        let mut thread = self.known(&self.waiting(), local, false);
        thread.waiting.push(meh_thread::Item {
            id: String::new(),
            what: What::Message {
                from_a_person: false,
            },
            starts: true,
        });
        if thread.state == State::Archived {
            thread.state = State::Resting;
        }
        matches!(next(&thread), Next::Hold { .. })
    }

    fn waiting(&self) -> Waiting {
        self.shared.store.with(|store| store.waiting(self.thread))
    }

    fn known(&self, waiting: &Waiting, local: &Local, between: bool) -> Thread {
        let items = waiting.iter().flatten().map(|item| meh_thread::Item {
            id: item.id.clone(),
            what: what(item, &self.summary),
            starts: item.starts,
        });
        Thread {
            state: self.state(between),
            is_behind: self.is_quitting
                || self.unsaved.is_some()
                || self.out_of_room
                || self.process.has_exited()
                || waiting.is_err(),
            told: self.told(),
            waiting: items.collect(),
            waits_for_you: local.waits_for_you,
            next_turn_is_free: local.next_turn_is_free,
            wakes: local.wakes,
            has_session: local.session.is_some(),
            has_place: self.slot.is_some(),
            account: self.account(),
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
        if self.local.is_stopping {
            return State::Stopping;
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
        if self.shared.launcher.is_ready(self.summary.profile) {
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
        (self.slot, self.waiting, self.starts_anyway) = (None, None, false);
    }
}

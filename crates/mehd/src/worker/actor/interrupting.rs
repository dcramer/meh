use super::Actor;
use crate::{
    runner::{GivenBack, InterruptOutcome},
    store::{
        Change, Local,
        inbox::{GO_ON, Item, ItemChange, may_be_in_a_session},
    },
    worker::Result,
};
use meh_proto::{
    event::{EventKind, TurnEnd},
    id::MessageId,
    thread::WaitsForYou,
};
use meh_thread::{Interrupt, PendingOutcome, coming};
use std::time::Duration;
use tokio::time::Instant;

pub(in crate::worker) const GIVES_WAY_WITHIN: Duration = Duration::from_secs(10);

impl Actor {
    pub(super) fn is_at_work(&self) -> bool {
        self.is_running() && self.process.is_in_use()
    }

    pub(super) async fn interrupt(
        &mut self,
        messages: Vec<MessageId>,
        keeps_what_runs: bool,
    ) -> Result<()> {
        self.catch_up().await;
        let mut local = self.next_local();
        if !self.is_at_work() || local.hold.is_stopping() || local.interrupt.is_some() {
            return Ok(());
        }
        if messages.is_empty() || self.is_yet_to_read(&messages) {
            local.hold.hears(true);
            if self.has_something_to_go_on_with(&local) {
                local.interrupt = Some(Interrupt::new(keeps_what_runs));
            }
            self.keep(local);
            return Ok(());
        }
        for message in messages {
            if !self.knows(Some(message))? {
                self.goes_now.insert(message, keeps_what_runs);
            }
        }
        Ok(())
    }

    fn is_yet_to_read(&self, messages: &[MessageId]) -> bool {
        let handed = self.unread_since_it_began();
        let handed = handed.iter().flat_map(|handover| self.told_in(handover));
        let mut unread = self.waiting_items().into_iter().chain(handed);
        unread.any(|item| item.is_one_of(messages))
    }

    pub(super) fn has_a_person_to_go_on_for(&self) -> bool {
        let local = self.next_local();
        if !self.is_at_work() || local.hold.why().is_some() || local.hold.is_stopping() {
            return false;
        }
        let handed = self.unread_since_it_began();
        let handed = handed.iter().flat_map(|handover| self.told_in(handover));
        let mut all = self.waiting_items().into_iter().chain(handed);
        all.any(|item| item.starts && item.what(&[]).is_from_a_person())
    }

    pub(super) fn told_in(&self, handover: &str) -> Vec<Item> {
        let store = &self.shared.store;
        let told = store.with(|store| store.told_in(self.thread, handover));
        told.unwrap_or_default()
    }

    fn starts_a_turn(&self, handover: &str) -> bool {
        self.told_in(handover).iter().any(|item| item.starts)
    }

    fn has_unread_to_go_on_with(&self) -> bool {
        let unread = self.unread_since_it_began();
        unread.iter().any(|handover| self.starts_a_turn(handover))
    }

    pub(super) fn drops_its_interrupt(&mut self, local: &mut Local) -> Vec<ItemChange> {
        self.gives_way_by = None;
        self.goes_now.clear();
        let interrupt = local.interrupt.take();
        let read = interrupt.map(|mut it| it.takes_read_since());
        let read = read.unwrap_or_default().into_iter();
        let is_known = |handover: &String| !local.just_heard.contains(handover);
        read.filter(is_known).map(ItemChange::Sure).collect()
    }

    pub(super) fn goes_on_without_an_interrupt(&mut self) {
        let mut local = self.next_local();
        if local.interrupt.is_none() {
            return;
        }
        let items = self.drops_its_interrupt(&mut local);
        self.happened(Change {
            items,
            local: Some(local),
            ..Change::default()
        });
    }

    fn unread_since_it_began(&self) -> Vec<String> {
        let began = &self.local.began_with;
        let unread = self.handed.iter().filter(|it| may_be_in_a_session(it));
        unread
            .filter(|it| began.as_ref() != Some(it))
            .cloned()
            .collect()
    }

    fn has_something_waiting(&self, local: &Local) -> bool {
        let (why, is_free) = (local.hold.why(), local.hold.next_turn_is_free);
        let asks_a_person = local.holds_a_question() || self.summary.asks_something();
        coming(
            &self.thread_inbox_items(),
            why,
            is_free,
            false,
            asks_a_person,
        ) == PendingOutcome::Starts
    }

    fn has_something_to_go_on_with(&self, local: &Local) -> bool {
        self.has_unread_to_go_on_with() || self.has_something_waiting(local)
    }

    pub(super) fn forget_an_interrupt_thats_over(&mut self) {
        let mut local = self.next_local();
        let is_under_way = self.gives_way_by.is_some() || self.needs_session_probe();
        if local.interrupt.is_none() || is_under_way || !self.unread_since_it_began().is_empty() {
            return;
        }
        let goes_on = self.has_something_waiting(&local);
        if !self.is_running() && !goes_on {
            local.hold.set(WaitsForYou::YouStoppedIt);
        }
        if !self.is_running() || !goes_on {
            let items = self.drops_its_interrupt(&mut local);
            self.happened(Change {
                items,
                local: Some(local),
                ..Change::default()
            });
        }
    }

    async fn moves_what_runs_to_the_background(&mut self) -> bool {
        let keeps = |it: &Interrupt| it.keeps_what_runs();
        if !self.local.interrupt.as_ref().is_some_and(keeps) {
            return false;
        }
        let Some(session) = self.process.session() else {
            return false;
        };
        let has_moved = session.move_to_background().await == Ok(true);
        if has_moved {
            self.goes_on_without_an_interrupt();
        }
        has_moved
    }

    pub(super) async fn interrupts_its_turn(&mut self) {
        if self.moves_what_runs_to_the_background().await {
            return;
        }
        let mut cant_say = false;
        for handover in self.unread_since_it_began() {
            let Some(session) = self.process.session() else {
                return;
            };
            match session.give_back(&handover).await {
                Ok(GivenBack::Back) => self.happened(Change {
                    items: vec![ItemChange::ComeBack {
                        handover,
                        is_doubtful: false,
                    }],
                    ..Change::default()
                }),
                Ok(GivenBack::Read) => {}
                Ok(GivenBack::CantSay) | Err(_) => cant_say = true,
            }
        }
        self.catch_up().await;
        if !self.is_at_work() {
            return self.look_soon(false);
        }
        let mut local = self.next_local();
        let may_have_unread = cant_say && self.has_unread_to_go_on_with();
        if !may_have_unread && !self.has_something_waiting(&local) {
            return self.goes_on_without_an_interrupt();
        }
        local.interrupt.get_or_insert_default().asks();
        self.keep(local);
        self.gives_way_by = Some(Instant::now() + GIVES_WAY_WITHIN);
        self.cancel_forms();
        let has_unread = self.first_unread_handover().is_some();
        if self.process.interrupt(has_unread).await != InterruptOutcome::Interrupted {
            self.ends_to_go_on().await;
        }
    }

    pub(super) async fn ends_to_go_on(&mut self) {
        self.catch_up().await;
        self.gives_way_by = None;
        if !self.is_at_work() {
            return self.look_soon(false);
        }
        let place = self.slot.take();
        self.end(false).await;
        self.slot = place;
        let mut change = self.clear_background_work(Some("Stopped this in the background"));
        change.events.push(EventKind::TurnFinished {
            end: TurnEnd::Interrupted,
            usage: Default::default(),
            nothing_for_you: false,
            goes_on: true,
        });
        change.items.push(ItemChange::WithdrawAll(GO_ON));
        let mut local = self.next_local();
        if let Some(interrupt) = &mut local.interrupt {
            let read = interrupt.takes_read_since().into_iter();
            change.items.extend(read.map(told_again));
        }
        change.local = Some(local);
        self.happened(change);
        self.look_soon(false);
    }

    pub(super) fn goes_on_after(
        &self,
        end: &TurnEnd,
        local: &mut Local,
        change: &mut Change,
    ) -> bool {
        let Some(interrupt) = &mut local.interrupt else {
            return false;
        };
        let was_cut_off = *end == TurnEnd::Interrupted;
        let read = interrupt.takes_read_since();
        let has_more = read.iter().any(|handover| self.starts_a_turn(handover))
            || self.has_something_to_go_on_with(local);
        let becomes = if was_cut_off {
            told_again
        } else {
            ItemChange::Sure
        };
        change.items.extend(read.into_iter().map(becomes));
        let goes_on = was_cut_off && has_more;
        if was_cut_off && !has_more {
            local.hold.set(WaitsForYou::YouStoppedIt);
        }
        local.interrupt.take_if(|_| !goes_on);
        goes_on
    }

    pub(super) fn cut_it_off(&self, local: &Local, handover: &String) -> bool {
        let is_the_turns_own = local.began_with.as_ref() == Some(handover);
        local.interrupt.is_some() && !is_the_turns_own && self.handed.contains(handover)
    }
}

fn told_again(handover: String) -> ItemChange {
    ItemChange::ComeBack {
        handover,
        is_doubtful: true,
    }
}

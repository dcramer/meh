use super::Actor;
use crate::runner::{CloseOutcome, CloseWhen};
use meh_thread::look_again_at;
use tokio::time::Instant;

impl Actor {
    fn may_rest(&self) -> bool {
        let summary = &self.summary;
        let is_at_work = summary.as_stored().running
            || summary.asks_something()
            || !summary.background.is_empty()
            || !summary.wake_ups.is_empty();
        let has_more_coming = !self.handed.is_empty()
            || self.waiting.is_some()
            || self.unsaved.is_some()
            || self.reconciling();
        self.process.is_running() && !is_at_work && !has_more_coming
    }

    pub(super) fn is_put_away(&self) -> bool {
        let summary = &self.summary;
        let goes_on_later = summary.asks_something()
            || summary.sign_in.is_some()
            || summary.pause().is_some_and(|pause| pause.goes_on)
            || look_again_at(&summary.waits).is_some();
        let is_at_it = self.process.is_running()
            || self.process.is_starting()
            || self.process.is_leaving()
            || self.looks.is_some()
            || self.setup.is_some()
            || self.unpacking.is_some()
            || self.cleaning.is_some()
            || self.asking.is_some();
        let has_more_to_save = self.is_behind()
            || self.out_of_room
            || !self.facts.is_empty()
            || !self.pending_script_acks.is_empty();
        let is_waited_for = !self.settling.is_empty()
            || !self.restores.is_empty()
            || !self.waiting_saved.is_empty();
        summary.archived.is_some()
            && !goes_on_later
            && !is_at_it
            && !has_more_to_save
            && !is_waited_for
            && self.would_rest()
    }

    pub(super) fn when_to_rest(&mut self) -> Option<Instant> {
        self.rests_at = if self.may_rest() {
            let from_now = || Instant::now() + self.shared.rests_after;
            Some(self.rests_at.unwrap_or_else(from_now))
        } else {
            None
        };
        self.rests_at
    }

    pub(super) async fn rest(&mut self) {
        self.rests_at = None;
        if self.process.is_running() && !self.process.has_said_more() {
            let has_stopped = self.closes_if_idle().await;
            if !has_stopped {
                tracing::info!("gen_ai.conversation.id" = %self.thread, "an idle agent stays open for what it still does");
            }
        }
    }

    pub(super) async fn closes_if_idle(&mut self) -> bool {
        if !self.process.is_running() {
            return true;
        }
        if self.close_agent(CloseWhen::Idle).await == CloseOutcome::Busy {
            return false;
        }
        self.catch_up().await;
        if self.process.is_running() {
            self.agent_was_cut_off(None);
            self.look_soon(false);
        }
        tracing::info!("gen_ai.conversation.id" = %self.thread, "stopped an idle agent");
        true
    }

    pub(super) fn makes_way(&self) -> Option<CloseWhen> {
        let (catalog, runtime) = (&*self.shared.catalog, &*self.shared.runtime);
        let pays = catalog.paid_with(self.summary.profile);
        if self.process.is_paid_otherwise(pays) {
            return Some(CloseWhen::Always);
        }
        let has_more = !self.summary.background.is_empty() || !self.summary.wake_ups.is_empty();
        let is_outdated = !has_more && self.process.wants_replacement(catalog, runtime);
        is_outdated.then_some(CloseWhen::MakeWay)
    }

    pub(super) async fn close_agent(&mut self, when: CloseWhen) -> CloseOutcome {
        let (outcome, ok) = self.process.close(when).await;
        if !ok {
            tracing::warn!("gen_ai.conversation.id" = %self.thread, "an agent didn't close");
        }
        outcome
    }
}

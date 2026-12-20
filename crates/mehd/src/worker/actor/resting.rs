use super::Actor;
use crate::runner::{CloseOutcome, CloseWhen};
use tokio::time::Instant;

impl Actor {
    fn may_rest(&self) -> bool {
        let summary = &self.summary;
        let is_at_work = summary.as_stored().running
            || summary.question.is_some()
            || !summary.background.is_empty()
            || !summary.wake_ups.is_empty();
        let has_more_coming = !self.handed.is_empty()
            || self.waiting.is_some()
            || self.unsaved.is_some()
            || self.reconciling();
        self.process.is_running() && !is_at_work && !has_more_coming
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
        if !self.process.is_running() || self.process.has_said_more() {
            return;
        }
        if self.close_agent(CloseWhen::Idle).await == CloseOutcome::Busy {
            return;
        }
        self.catch_up().await;
        if self.process.is_running() {
            self.agent_was_cut_off(None);
            self.look_soon(false);
        }
        tracing::info!("gen_ai.conversation.id" = %self.thread, "stopped an idle agent");
    }

    pub(super) fn agent_is_outdated(&self) -> bool {
        let has_more = !self.summary.background.is_empty() || !self.summary.wake_ups.is_empty();
        !has_more
            && self
                .process
                .wants_replacement(&*self.shared.catalog, &*self.shared.runtime)
    }

    pub(super) async fn close_agent(&mut self, when: CloseWhen) -> CloseOutcome {
        let (outcome, ok) = self.process.close(when).await;
        if !ok {
            tracing::warn!("gen_ai.conversation.id" = %self.thread, "an agent didn't close");
        }
        outcome
    }
}

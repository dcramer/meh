use super::{Actor, CLOSES_WITHIN};
use crate::processes;
use tokio::time::Instant;

impl Actor {
    fn may_rest(&self) -> bool {
        let summary = &self.summary;
        let is_at_work = summary.as_stored().running
            || summary.question.is_some()
            || !summary.background.is_empty()
            || !summary.wake_ups.is_empty();
        let has_more_coming =
            self.local.unheard.is_some() || self.waiting.is_some() || !self.unwritten.is_empty();
        self.agent.is_some() && !is_at_work && !has_more_coming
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
        let Some((agent, outputs)) = &self.agent else {
            return;
        };
        if !outputs.is_empty() || !agent.can_rest() {
            return;
        }
        self.close_agent().await;
        self.catch_up().await;
        if self.agent.is_some() {
            self.agent_died(None).await;
        }
        tracing::info!("gen_ai.conversation.id" = %self.thread, "stopped an idle agent");
    }

    pub(super) fn agent_is_outdated(&self) -> bool {
        let has_more = !self.summary.background.is_empty() || !self.summary.wake_ups.is_empty();
        let agent = self.agent.as_ref().filter(|_| !has_more);
        agent.is_some_and(|(agent, outputs)| {
            let is_old = self.has_new_tools || agent.is_outdated();
            is_old && outputs.is_empty() && agent.can_rest()
        })
    }

    pub(super) async fn close_agent(&mut self) {
        let Some((agent, _)) = &mut self.agent else {
            return;
        };
        processes::remember_whose_is_what().await;
        let closed = tokio::time::timeout(CLOSES_WITHIN, agent.close()).await;
        if matches!(closed, Ok(Ok(()))) {
            self.counted_at_its_start = None;
        } else {
            tracing::warn!("gen_ai.conversation.id" = %self.thread, "an agent didn't close");
        }
    }
}

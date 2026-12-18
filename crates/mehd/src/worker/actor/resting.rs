use super::{Actor, CLOSES_WITHIN};
use tokio::time::Instant;

impl Actor {
    fn may_rest(&self) -> bool {
        let summary = &self.summary;
        let is_at_work = summary.running
            || summary.question.is_some()
            || !summary.background.is_empty()
            || !summary.wake_ups.is_empty();
        let has_more_coming = self.local.unheard.is_some()
            || self.waiting.is_some()
            || self.setup.is_some()
            || self.cleaning.is_some()
            || !self.unwritten.is_empty();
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

    pub(super) async fn close_agent(&mut self) {
        let Some((agent, _)) = &mut self.agent else {
            return;
        };
        let closed = tokio::time::timeout(CLOSES_WITHIN, agent.close()).await;
        if !matches!(closed, Ok(Ok(()))) {
            tracing::warn!("gen_ai.conversation.id" = %self.thread, "an agent didn't close");
        }
    }
}

pub(super) async fn comes(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

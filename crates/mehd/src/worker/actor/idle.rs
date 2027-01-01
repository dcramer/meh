use super::Actor;
use crate::runner::{CloseOutcome, CloseWhen};
use meh_thread::look_again_at;
use std::time::Duration;
use tokio::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AgentGone {
    Gone,
    NotCertain(String),
}

impl Actor {
    fn can_close_idle_agent(&self) -> bool {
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

    pub(super) fn can_exit_archived(&self) -> bool {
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
            || self.session_probe.is_some();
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
            && self.is_next_step_idle()
    }

    pub(super) fn idle_close_deadline(&mut self) -> Option<Instant> {
        self.idle_close_at = if self.can_close_idle_agent() {
            let renews_now =
                !self.renewal_was_busy && self.waits_for_new_tools().is_ok_and(|waits| waits);
            let closes_after = match renews_now {
                true => Duration::ZERO,
                false => self.shared.idle_close_after,
            };
            let from_now = || Instant::now() + closes_after;
            Some(self.idle_close_at.unwrap_or_else(from_now))
        } else {
            self.renewal_was_busy = false;
            None
        };
        self.idle_close_at
    }

    pub(super) async fn close_if_idle_deadline(&mut self) {
        self.idle_close_at = None;
        if self.process.is_running() && !self.process.has_said_more() {
            let has_stopped = self.close_idle_agent().await;
            self.renewal_was_busy = !has_stopped;
            if !has_stopped {
                tracing::info!("gen_ai.conversation.id" = %self.thread, "an idle agent stays open for what it still does");
            }
        }
    }

    pub(super) async fn close_idle_agent(&mut self) -> bool {
        if !self.process.is_running() {
            return true;
        }
        if self.close_agent(CloseWhen::Idle).await.0 == CloseOutcome::Busy {
            return false;
        }
        tracing::info!("gen_ai.conversation.id" = %self.thread, "stopped an idle agent");
        true
    }

    pub(super) fn replacement_close_reason(&self) -> Option<CloseWhen> {
        let (catalog, runtime) = (&*self.shared.catalog, &*self.shared.runtime);
        let pays = catalog.paid_with(self.summary.profile);
        if self.process.is_paid_otherwise(pays) {
            return Some(CloseWhen::Always);
        }
        let has_more = !self.summary.background.is_empty() || !self.summary.wake_ups.is_empty();
        let env_now = catalog.env_hash(self.summary.profile);
        let is_outdated = !has_more
            && self
                .process
                .wants_replacement(self.local.renewal.is_due, env_now, catalog, runtime);
        is_outdated.then_some(CloseWhen::Idle)
    }

    pub(super) async fn close_agent(&mut self, when: CloseWhen) -> (CloseOutcome, bool) {
        let (outcome, ok) = self.process.close(when).await;
        if !ok {
            tracing::warn!("gen_ai.conversation.id" = %self.thread, "an agent didn't close");
        }
        if outcome != CloseOutcome::Busy {
            self.catch_up().await;
            self.process.leave();
            self.wake_waiting_saved();
            self.look_soon(false);
        }
        (outcome, ok)
    }

    #[cfg_attr(not(test), expect(dead_code, reason = "the handoff will call it"))]
    pub(super) async fn close_agent_for_handoff(&mut self) -> AgentGone {
        self.lost_output = false;
        if self.process.is_starting() {
            return AgentGone::NotCertain("the agent is still starting".to_owned());
        }
        let run_id = self.process.run_id().map(str::to_owned);
        if run_id.is_some() {
            let (outcome, ok) = self.close_agent(CloseWhen::Always).await;
            if !ok || outcome == CloseOutcome::Busy {
                return AgentGone::NotCertain("the agent didn't close".to_owned());
            }
        }
        if self.unsaved.is_some() || self.lost_output {
            return AgentGone::NotCertain("the agent's last output wasn't saved".to_owned());
        }
        if let Some(run_id) = run_id {
            let Some((ended_run, ended_seq)) = self.process.ended().cloned() else {
                return AgentGone::NotCertain("the agent didn't report its end".to_owned());
            };
            let saved = self
                .local
                .run
                .as_ref()
                .filter(|run| run.id == run_id)
                .map_or(0, |run| run.acked);
            if ended_run != run_id || saved < ended_seq.saturating_sub(1) {
                return AgentGone::NotCertain("the agent's last output wasn't saved".to_owned());
            }
        }
        match self
            .shared
            .runtime
            .stop_processes(&[self.thread], None)
            .await
        {
            Ok(()) => AgentGone::Gone,
            Err(why) => AgentGone::NotCertain(format!("the thread's processes didn't stop: {why}")),
        }
    }
}

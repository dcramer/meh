use super::Actor;
use super::process::{CloseAgentOutcome, ClosingAction};
use crate::runner::CloseWhen;
use meh_thread::look_again_at;
use std::time::Duration;
use tokio::time::Instant;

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
        self.process.is_running() && !self.process.is_closing() && !is_at_work && !has_more_coming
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
            || self.closing.is_some()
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
        match self.close_agent(CloseWhen::Idle).await {
            CloseAgentOutcome::Done => {
                self.catch_up().await;
                self.handle_agent_disconnect(None);
                self.look_soon(false);
                tracing::info!("gen_ai.conversation.id" = %self.thread, "stopped an idle agent");
                true
            }
            CloseAgentOutcome::Busy => false,
            CloseAgentOutcome::Retrying => {
                tracing::info!("gen_ai.conversation.id" = %self.thread, "an idle agent hasn't closed yet");
                false
            }
            CloseAgentOutcome::GaveUp => false,
        }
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
        is_outdated.then_some(CloseWhen::MakeWay)
    }

    pub(super) async fn close_agent(&mut self, when: CloseWhen) -> CloseAgentOutcome {
        let result = match self.process.is_closing() {
            true => {
                let action = match self.process.closing_action() {
                    Some(ClosingAction::Close(_)) | None => ClosingAction::Close(when),
                    Some(action) => action,
                };
                self.process.request_close(action).await
            }
            false => self.process.close(when).await,
        };
        let outcome = self.handle_process_close(result).await;
        if matches!(
            outcome,
            CloseAgentOutcome::Retrying | CloseAgentOutcome::GaveUp
        ) {
            tracing::warn!("gen_ai.conversation.id" = %self.thread, "an agent didn't close");
        }
        outcome
    }
}

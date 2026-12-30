use super::LocalDevice;
use crate::{
    gateway_client::GATEWAY_IS_OLDER,
    log_error,
    store::{Reads, SavedOutcome},
    tools::saved_call,
    worker::{AskedPermission, WorkerError},
};
use meh_link::{
    api::{
        permissions::{OutcomeReceipt, PermissionAnswer, PermissionOutcome},
        worker_rpc,
    },
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::id::{PermissionId, ThreadId};
use serde_json::Value;
use std::{collections::BTreeMap, time::Duration};
use tokio::time::Instant;

const GETS_READY_WITHIN: Duration = Duration::from_secs(10 * 60);
const LOOKS_AGAIN_AFTER: Duration = Duration::from_secs(5);
const IS_OVER_ALREADY: &str =
    "That request is over already. meh tells you right after this how it ended.";

type Unfinished = BTreeMap<(ThreadId, PermissionId), Instant>;

fn in_plain_words(why: RpcError) -> RpcError {
    match why.kind {
        RpcErrorKind::TooOld => RpcError::new(RpcErrorKind::TooOld, GATEWAY_IS_OLDER),
        _ => why,
    }
}

impl LocalDevice {
    pub async fn read_settings(&self, thread: ThreadId, about: &str) -> Result<String, RpcError> {
        let about = about.to_owned();
        let asked = worker_rpc::ReadSettings { thread, about };
        self.ask_with_retry(asked).await.map_err(in_plain_words)
    }

    pub async fn ask_permission(
        &self,
        thread: ThreadId,
        call: &str,
        change: String,
        with: Value,
    ) -> Result<String, RpcError> {
        let asked = worker_rpc::Permission {
            thread,
            call: call.to_owned(),
            change,
            with,
        };
        let answer = self.ask_with_retry(asked).await.map_err(in_plain_words)?;
        self.record_permission_answer(thread, call, answer).await
    }

    pub(crate) async fn record_permission_answer(
        &self,
        thread: ThreadId,
        call: &str,
        answer: PermissionAnswer,
    ) -> Result<String, RpcError> {
        let says = match (&answer.permission, &answer.outcome) {
            (Some(_), Some(_)) => IS_OVER_ALREADY.to_owned(),
            (None, Some(outcome)) => outcome.for_the_agent.clone(),
            (_, None) => answer.for_the_agent,
        };
        let asked = AskedPermission {
            permission: answer.permission,
            note: answer.note,
            outcome: answer.outcome,
            tool_call: saved_call(Some(call).filter(|call| !call.is_empty()), &says),
        };
        self.worker().asked_permission(thread, asked).await?;
        self.0.permission_outcomes.notify_one();
        Ok(says)
    }

    pub(super) async fn take_outcome(
        &self,
        thread: ThreadId,
        permission: PermissionId,
        outcome: PermissionOutcome,
    ) -> Result<OutcomeReceipt, WorkerError> {
        let outcome = SavedOutcome::new(permission, outcome);
        self.worker().save_outcome(thread, outcome).await?;
        self.0.permission_outcomes.notify_one();
        let pending = |reads: Reads<'_>| reads.pending_outcomes();
        let pending = self.worker().look_up(pending)?;
        let mut pending = pending.iter();
        let is_pending = pending.any(|(of, its)| *of == thread && its.permission == permission);
        Ok(OutcomeReceipt {
            is_noted: !is_pending,
        })
    }

    pub async fn follow_permission_outcomes(self) {
        let mut unfinished = Unfinished::new();
        loop {
            let finished = self.finish_outcomes(&mut unfinished).await;
            let failed = log_error("couldn't tell agents what became of requests", finished);
            let looks_again = failed.is_none() || !unfinished.is_empty();
            tokio::select! {
                () = self.0.permission_outcomes.notified() => {}
                () = tokio::time::sleep(LOOKS_AGAIN_AFTER), if looks_again => {}
            }
        }
    }

    async fn finish_outcomes(&self, unfinished: &mut Unfinished) -> Result<(), WorkerError> {
        let pending = self.worker().look_up(|reads| reads.pending_outcomes())?;
        let pending = pending.into_iter();
        let pending: Vec<_> = pending
            .map(|(thread, its)| (thread, its.permission))
            .collect();
        unfinished.retain(|its, _| pending.contains(its));
        let Some(readiness) = self.readiness(GETS_READY_WITHIN * 2) else {
            return Ok(());
        };
        for its in pending {
            let since = *unfinished.entry(its).or_insert_with(Instant::now);
            if !readiness.is_settled && since.elapsed() < GETS_READY_WITHIN {
                continue;
            }
            let (thread, permission) = its;
            let not_ready = readiness.not_ready.clone();
            let told = self
                .worker()
                .finish_outcome(thread, permission, not_ready)
                .await;
            if log_error("couldn't tell an agent what became of a request", told).is_some() {
                unfinished.remove(&its);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

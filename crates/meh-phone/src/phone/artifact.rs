use super::{Actor, Done};
use crate::drafts;
use meh_client::{
    artifact_host::ArtifactAction,
    artifact_store::{ApplyEventResult, NEEDS_A_NEWER_APP},
    drafts::Of,
};
use meh_link::{
    api::{
        ErrorCode,
        artifacts::{
            ArtifactEvent, ArtifactInspectEvent, ClaimArtifactEval, ClaimArtifactEvalReply,
            ClientEvalReply, DeleteArtifact, ListArtifactVersions, ListArtifactVersionsReply,
            MAX_EVAL_TIMEOUT_MS, ManageArtifact, ManageArtifactAction, MutateArtifactState,
            ReadArtifact, ReadArtifactReply, ReplyArtifactEval, ReportArtifactDiagnostic,
            UpdateArtifactFrame,
        },
    },
    client::ClientError,
};
use meh_proto::{
    artifact::{ArtifactKind, ArtifactMessageOrigin, ArtifactSummary, StateMutationOutcome},
    id::{ArtifactId, DeviceId, ThreadId},
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ArtifactManageAfter {
    None,
    ToastArchived,
    Toast(String),
    Moved {
        toast: String,
        previous_owner: ThreadId,
        back_label: String,
        was_sandboxed: bool,
        can_undo_owner: bool,
    },
    Reload,
}

impl Actor {
    pub(super) fn tell_artifact(&self) {
        self.tell(self.artifact.snapshot_json(&self.board));
    }

    pub(super) fn open_artifact(&mut self, thread: Option<ThreadId>, artifact: ArtifactId) {
        let had_confirm = self.artifact.has_pending_confirmation();
        let eval_allowed = !self.board.artifacts().is_eval_paused(artifact);
        self.artifact.open(thread, artifact, eval_allowed);
        if had_confirm {
            self.tell(json!({"heard": "confirm_artifact_action"}));
        }
        self.artifact.set_look(&self.look);
        self.dirty = true;
        self.artifact.sync_glances(&self.board);
        self.tell_artifact();
        self.fetch_artifact();
        self.follow_artifact();
        self.inspect_artifact();
        self.drain_artifact_mutations();
    }

    pub(super) fn close_artifact(&mut self) {
        if let Some((_, artifact)) = self.artifact.active() {
            if let Some(active) = self.artifact.take_active_eval() {
                self.artifact.end_capture();
                self.artifact.cancel_eval();
                self.send_artifact_eval_reply(
                    artifact,
                    active.eval_id,
                    ClientEvalReply::Indeterminate {
                        reason: "artifact closed while inspection was running".to_owned(),
                    },
                );
            }
            if let Some(gateway) = self.board.link.as_ref().map(|l| l.paired().gateway) {
                let sub_id = self.artifact.follow_generation();
                if sub_id > 0 {
                    self.board
                        .artifacts_mut()
                        .unsubscribe(gateway, artifact, sub_id);
                } else {
                    self.board
                        .artifacts_mut()
                        .release_in_flight(gateway, artifact, None);
                }
            }
        }
        let had_confirm = self.artifact.has_pending_confirmation();
        self.artifact.close();
        self.dirty = true;
        if had_confirm {
            self.tell(json!({"heard": "confirm_artifact_action"}));
        }
        self.tell_artifact();
    }

    pub(super) fn artifact_visible(&mut self, on: bool) {
        self.artifact.set_visible(on);
        if !on
            && let Some((_, artifact)) = self.artifact.active()
            && let Some(active) = self.artifact.take_active_eval()
        {
            self.artifact.set_eval_timeout_abort(None);
            self.artifact.end_capture();
            self.artifact.cancel_eval();
            self.send_artifact_eval_reply(
                artifact,
                active.eval_id,
                ClientEvalReply::Indeterminate {
                    reason: "frame hidden while inspection was running".to_owned(),
                },
            );
            if active.ran_script {
                self.artifact.reset_for_recreate();
                self.tell(json!({"heard": "recreate_artifact_web"}));
            }
            self.tell_artifact();
        }
        self.push_artifact_inspect_state();
        if on && self.artifact.active().is_some() {
            if let Some(gateway) = self.board.link.as_ref().map(|l| l.paired().gateway) {
                self.artifact
                    .sync_host(gateway, &mut self.board, &self.look);
            }
            self.push_artifact_subscriptions();
            self.drain_artifact_mutations();
        }
    }

    pub(super) fn inspect_artifact(&mut self) {
        let Some((thread, artifact)) = self.artifact.active() else {
            return;
        };
        let Some(link) = self.board.link.clone() else {
            return;
        };
        self.artifact.sync_inspect_watch();
        let rx = self.artifact.inspect_state_rx();
        let frame_id = self.artifact.frame_id().to_owned();
        let generation = self.artifact.generation();
        let mut following = link.inspect_artifact(artifact, frame_id, thread, rx);
        let done = self.done.clone();
        let handle = self.runtime.spawn(async move {
            while let Some(event) = following.news.recv().await {
                if done
                    .send(Done::ArtifactInspectEvent(generation, artifact, event))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.artifact.set_inspect_abort(Some(handle.abort_handle()));
    }

    pub(super) fn push_artifact_inspect_state(&mut self) {
        let state = self.artifact.bump_and_sync_inspect_watch();
        let Some((_, artifact)) = self.artifact.active() else {
            return;
        };
        let Some(link) = self.board.link.clone() else {
            return;
        };
        let req = UpdateArtifactFrame {
            artifact,
            frame_id: self.artifact.frame_id().to_owned(),
            seq: state.seq,
            version: state.version,
            visible: state.visible,
            eval_allowed: state.eval_allowed,
        };
        self.runtime.spawn(async move {
            let _ = link.tell(req).await;
        });
    }

    fn clear_active_eval_for_reload(&mut self, artifact: ArtifactId, reason: &str) {
        self.artifact.set_eval_timeout_abort(None);
        if let Some(active) = self.artifact.take_active_eval() {
            self.artifact.end_capture();
            self.artifact.cancel_eval();
            self.send_artifact_eval_reply(
                artifact,
                active.eval_id,
                ClientEvalReply::Indeterminate {
                    reason: reason.to_owned(),
                },
            );
        }
    }

    fn send_artifact_eval_reply(
        &self,
        artifact: ArtifactId,
        eval_id: String,
        reply: ClientEvalReply,
    ) {
        let Some(link) = self.board.link.clone() else {
            return;
        };
        let req = ReplyArtifactEval {
            artifact,
            eval_id,
            frame_id: self.artifact.frame_id().to_owned(),
            reply,
        };
        self.runtime.spawn(async move {
            let _ = link.tell(req).await;
        });
    }

    pub(super) fn finish_artifact_inspect_event(
        &mut self,
        generation: u64,
        artifact: ArtifactId,
        event: ArtifactInspectEvent,
    ) {
        if self.artifact.generation() != generation
            || self.artifact.active().map(|(_, id)| id) != Some(artifact)
            || self.artifact.is_previewing()
        {
            return;
        }
        let ArtifactInspectEvent::EvalPending {
            eval_id,
            agent_name,
            ..
        } = event;
        if !self.artifact.eval_allowed()
            || !self.artifact.is_open_and_visible()
            || !self.artifact.is_visible()
            || self.artifact.active_eval().is_some()
        {
            return;
        }
        let Some(version) = self.artifact.loaded_version() else {
            return;
        };
        let Some(link) = self.board.link.clone() else {
            return;
        };
        let frame_id = self.artifact.frame_id().to_owned();
        let done = self.done.clone();
        self.runtime.spawn(async move {
            let res = link
                .tell(ClaimArtifactEval {
                    artifact,
                    eval_id: eval_id.clone(),
                    frame_id,
                    version,
                })
                .await;
            let _ = done.send(Done::ArtifactEvalClaimed(
                generation, artifact, version, eval_id, agent_name, res,
            ));
        });
    }

    pub(super) fn finish_artifact_eval_claimed(
        &mut self,
        generation: u64,
        artifact: ArtifactId,
        version: u64,
        eval_id: String,
        agent_name: Option<String>,
        res: Result<ClaimArtifactEvalReply, ClientError>,
    ) {
        let Ok(reply) = res else {
            return;
        };
        if self.artifact.generation() != generation
            || self.artifact.active().map(|(_, id)| id) != Some(artifact)
        {
            self.send_artifact_eval_reply(
                artifact,
                eval_id,
                ClientEvalReply::Indeterminate {
                    reason: "artifact closed before script ran".to_owned(),
                },
            );
            return;
        }
        if !self.artifact.eval_allowed() {
            self.send_artifact_eval_reply(artifact, eval_id, ClientEvalReply::StoppedByUser);
            return;
        }
        if self.artifact.is_previewing() {
            self.send_artifact_eval_reply(
                artifact,
                eval_id,
                ClientEvalReply::Indeterminate {
                    reason: "user is previewing another version".to_owned(),
                },
            );
            return;
        }
        if self.artifact.loaded_version() != Some(version)
            || !self.artifact.is_open_and_visible()
            || !self.artifact.is_visible()
        {
            self.send_artifact_eval_reply(
                artifact,
                eval_id,
                ClientEvalReply::Indeterminate {
                    reason: "frame reloaded or hidden before script ran".to_owned(),
                },
            );
            return;
        }
        let wait_ms = reply.remaining_ms.min(MAX_EVAL_TIMEOUT_MS);
        if wait_ms < 50 {
            self.send_artifact_eval_reply(
                artifact,
                eval_id,
                ClientEvalReply::Indeterminate {
                    reason: "evaluation deadline expired before script ran".to_owned(),
                },
            );
            return;
        }
        if reply.script.trim().is_empty() && reply.screenshot {
            self.artifact.begin_capture();
            self.artifact
                .set_active_eval(Some(crate::panel::artifact_view::ActiveArtifactEval {
                    eval_id: eval_id.clone(),
                    agent_name,
                    wants_screenshot: true,
                    ran_script: false,
                    pending_value: Some(Value::Null),
                }));
            let done = self.done.clone();
            let timeout_eval = eval_id.clone();
            let handle = self.runtime.spawn(async move {
                tokio::time::sleep(Duration::from_millis(wait_ms)).await;
                let _ = done.send(Done::ArtifactEvalTimedOut(
                    generation,
                    artifact,
                    timeout_eval,
                ));
            });
            self.artifact
                .set_eval_timeout_abort(Some(handle.abort_handle()));
            self.tell_artifact();
            self.tell(json!({"heard": "snapshot_artifact", "eval_id": eval_id}));
            return;
        }
        match self.artifact.start_eval(eval_id.clone(), reply.script) {
            Ok(()) => {
                self.artifact.set_active_eval(Some(
                    crate::panel::artifact_view::ActiveArtifactEval {
                        eval_id: eval_id.clone(),
                        agent_name,
                        wants_screenshot: reply.screenshot,
                        ran_script: true,
                        pending_value: None,
                    },
                ));
                let done = self.done.clone();
                let handle = self.runtime.spawn(async move {
                    tokio::time::sleep(Duration::from_millis(wait_ms)).await;
                    let _ = done.send(Done::ArtifactEvalTimedOut(generation, artifact, eval_id));
                });
                self.artifact
                    .set_eval_timeout_abort(Some(handle.abort_handle()));
                self.tell_artifact();
            }
            Err(why) => {
                self.send_artifact_eval_reply(
                    artifact,
                    eval_id,
                    ClientEvalReply::Indeterminate {
                        reason: why.to_owned(),
                    },
                );
            }
        }
    }

    pub(super) fn finish_artifact_snapshot(
        &mut self,
        eval_id: String,
        png_base64: Option<String>,
        error: Option<String>,
    ) {
        let Some((_, artifact)) = self.artifact.active() else {
            return;
        };
        let matches = self
            .artifact
            .active_eval()
            .is_some_and(|a| a.eval_id == eval_id && a.wants_screenshot);
        if !matches {
            return;
        }
        self.artifact.set_eval_timeout_abort(None);
        self.artifact.end_capture();
        let Some(active) = self.artifact.take_active_eval() else {
            return;
        };
        let value = active.pending_value.unwrap_or(Value::Null);
        let reply = if let Some(err) = error.filter(|e| !e.is_empty()) {
            ClientEvalReply::Error { message: err }
        } else if let Some(data) = png_base64.filter(|s| !s.is_empty()) {
            if data.len() > meh_link::api::artifacts::MAX_EVAL_SCREENSHOT_BASE64_BYTES {
                ClientEvalReply::Error {
                    message: "captured artifact screenshot exceeds maximum size".to_owned(),
                }
            } else {
                ClientEvalReply::Ok {
                    value,
                    screenshot_png_base64: Some(data),
                }
            }
        } else {
            ClientEvalReply::Error {
                message: "artifact screenshot capture returned empty image".to_owned(),
            }
        };
        self.send_artifact_eval_reply(artifact, eval_id, reply);
        self.tell_artifact();
    }

    pub(super) fn finish_artifact_eval_timeout(
        &mut self,
        generation: u64,
        artifact: ArtifactId,
        eval_id: String,
    ) {
        if self.artifact.generation() != generation
            || self.artifact.active().map(|(_, id)| id) != Some(artifact)
        {
            return;
        }
        if self
            .artifact
            .active_eval()
            .is_some_and(|active| active.eval_id == eval_id)
        {
            let ran_script = self
                .artifact
                .take_active_eval()
                .is_some_and(|active| active.ran_script);
            self.artifact.set_eval_timeout_abort(None);
            self.artifact.end_capture();
            self.artifact.cancel_eval();
            self.send_artifact_eval_reply(
                artifact,
                eval_id,
                ClientEvalReply::Indeterminate {
                    reason: "frame timed out while running inspection".to_owned(),
                },
            );
            if ran_script {
                self.artifact.reset_for_recreate();
                self.tell(json!({"heard": "recreate_artifact_web"}));
                self.push_artifact_inspect_state();
            }
            self.tell_artifact();
        }
    }

    pub(super) fn stop_artifact_eval(&mut self) {
        let Some((_, artifact)) = self.artifact.active() else {
            return;
        };
        self.board.artifacts_mut().set_eval_paused(artifact, true);
        self.artifact.set_eval_allowed(false);
        self.artifact.set_eval_timeout_abort(None);
        let running = self.artifact.take_active_eval();
        self.push_artifact_inspect_state();
        if let Some(active) = running {
            self.artifact.end_capture();
            self.artifact.cancel_eval();
            self.send_artifact_eval_reply(artifact, active.eval_id, ClientEvalReply::StoppedByUser);
            if active.ran_script {
                self.artifact.reset_for_recreate();
                self.tell(json!({"heard": "recreate_artifact_web"}));
                self.push_artifact_inspect_state();
            }
        }
        self.tell_artifact();
    }

    pub(super) fn resume_artifact_eval(&mut self) {
        let Some((_, artifact)) = self.artifact.active() else {
            return;
        };
        self.board.artifacts_mut().set_eval_paused(artifact, false);
        self.artifact.set_eval_allowed(true);
        self.push_artifact_inspect_state();
        self.tell_artifact();
    }

    pub(super) fn refresh_offline_artifact_if_online(&mut self) {
        if !self.board.is_up_to_date() {
            return;
        }
        let Some((_, artifact)) = self.artifact.active() else {
            return;
        };
        let Some(summary) = self.board.index.artifacts.get(&artifact) else {
            return;
        };
        let owner_offline =
            meh_client::artifact_store::owner_offline_device(&self.board.index, summary, true);
        if self.artifact.offline_device().is_some() && owner_offline.is_none() {
            self.fetch_artifact();
            self.follow_artifact();
        } else if self.artifact.offline_device().is_none() && owner_offline.is_some() {
            self.artifact.set_offline_device(owner_offline);
            self.tell_artifact();
        }
    }

    pub(super) fn fetch_artifact(&mut self) {
        let Some((_, artifact)) = self.artifact.active() else {
            return;
        };
        let Some(link) = self.board.link.clone() else {
            self.artifact.set_loading(false);
            self.artifact
                .set_error(Some("Not connected to gateway".to_owned()));
            self.tell_artifact();
            return;
        };
        let gateway = link.paired().gateway;
        let cached_version = {
            let store = self.board.artifacts_mut();
            if store.has_cached_snapshot(gateway, artifact) {
                let files = store.summary_of_files(gateway, artifact);
                files.map(|its| its.latest_version)
            } else {
                None
            }
        };
        if let Some(ver) = cached_version
            && self.artifact.loaded_version().is_none()
        {
            self.artifact.set_loaded_version(Some(ver));
            self.artifact
                .sync_host(gateway, &mut self.board, &self.look);
        }
        let known_hashes = self.board.artifacts().known_hashes_for(gateway, artifact);
        let generation = self.artifact.generation();
        self.artifact.set_loading(true);
        self.artifact.set_error(None);
        self.tell_artifact();
        let done = self.done.clone();
        let handle = self.runtime.spawn(async move {
            let reply = link
                .tell(ReadArtifact {
                    artifact,
                    version: None,
                    known_state_rev: None,
                    known_hashes,
                })
                .await;
            let _ = done.send(Done::ArtifactRead(generation, gateway, artifact, reply));
        });
        self.artifact.set_fetch_abort(Some(handle.abort_handle()));
    }

    pub(super) fn follow_artifact(&mut self) {
        let Some((_, artifact)) = self.artifact.active() else {
            return;
        };
        let Some(link) = self.board.link.clone() else {
            return;
        };
        let gateway = link.paired().gateway;
        let prev_sub = self.artifact.follow_generation();
        if prev_sub > 0 {
            self.board
                .artifacts_mut()
                .unsubscribe(gateway, artifact, prev_sub);
        }
        let generation = self.board.artifacts_mut().subscribe(gateway, artifact);
        self.artifact.set_follow_generation(generation);
        let mut following = link.follow_artifact(artifact);
        let done = self.done.clone();
        let handle = self.runtime.spawn(async move {
            while let Some(event) = following.news.recv().await {
                let is_deleted = matches!(event, ArtifactEvent::Deleted);
                if done
                    .send(Done::ArtifactEvent(generation, gateway, artifact, event))
                    .is_err()
                    || is_deleted
                {
                    break;
                }
            }
        });
        self.artifact.set_follow_abort(Some(handle.abort_handle()));
    }

    pub(super) fn drain_artifact_mutations(&mut self) {
        if self.artifact.is_draining() {
            return;
        }
        let Some((_, artifact)) = self.artifact.active() else {
            return;
        };
        let Some(link) = self.board.link.clone() else {
            return;
        };
        let gateway = link.paired().gateway;
        let owner = {
            let id = self.artifact.follow_generation();
            (id > 0).then_some(id)
        };
        let Some(mutation) = self
            .board
            .artifacts_mut()
            .next_mutation_to_send(gateway, artifact, owner)
        else {
            return;
        };
        self.artifact.set_draining(true);
        let op_id = mutation.operation_id.clone();
        let done = self.done.clone();
        let handle = self.runtime.spawn(async move {
            let res = link.tell(MutateArtifactState { artifact, mutation }).await;
            let _ = done.send(Done::ArtifactMutation(gateway, artifact, op_id, res));
        });
        self.artifact.set_drain_abort(Some(handle.abort_handle()));
    }

    pub(super) fn finish_artifact_read(
        &mut self,
        generation: u64,
        gateway: DeviceId,
        artifact: ArtifactId,
        reply: Result<ReadArtifactReply, ClientError>,
    ) {
        if self.artifact.generation() != generation
            || self.artifact.active().map(|(_, id)| id) != Some(artifact)
        {
            return;
        }
        self.artifact.set_loading(false);
        match reply {
            Ok(reply) if reply.summary.kind == ArtifactKind::Unknown => {
                self.artifact.set_offline_device(None);
                self.artifact.set_error(Some(NEEDS_A_NEWER_APP.to_owned()));
            }
            Ok(reply) => {
                self.artifact.set_deleted(false);
                self.artifact.set_offline_device(None);
                self.artifact.set_error(None);
                if self
                    .artifact
                    .loaded_version()
                    .is_some_and(|prev| prev != reply.summary.latest_version)
                {
                    self.clear_active_eval_for_reload(
                        artifact,
                        "artifact updated to a new version",
                    );
                }
                self.artifact
                    .set_loaded_version(Some(reply.summary.latest_version));
                self.board
                    .artifacts_mut()
                    .apply_read_reply(gateway, artifact, reply);
                self.artifact
                    .sync_host(gateway, &mut self.board, &self.look);
                self.drain_artifact_mutations();
            }
            Err(ClientError::Refused {
                code: ErrorCode::Gone,
                ..
            }) => {
                self.artifact.set_offline_device(None);
                self.artifact.set_deleted(true);
            }
            Err(ClientError::Refused {
                code: ErrorCode::Offline,
                ref message,
                ..
            }) => {
                let device_name = {
                    let summary = self.board.index.artifacts.get(&artifact);
                    meh_client::artifact_store::extract_offline_device_name(
                        &self.board.index,
                        summary,
                        message,
                    )
                };
                if self
                    .board
                    .artifacts_mut()
                    .has_cached_snapshot(gateway, artifact)
                {
                    if self.artifact.loaded_version().is_none()
                        && let Some(ver) = self
                            .board
                            .artifacts()
                            .summary_of_files(gateway, artifact)
                            .map(|its| its.latest_version)
                    {
                        self.artifact.set_loaded_version(Some(ver));
                    }
                    self.artifact.set_offline_device(Some(device_name));
                    self.artifact.set_error(None);
                    self.artifact
                        .sync_host(gateway, &mut self.board, &self.look);
                } else {
                    self.artifact.set_offline_device(Some(device_name.clone()));
                    self.artifact.set_error(Some(
                        meh_client::artifact_store::offline_unavailable_label(&device_name),
                    ));
                }
            }
            Err(err) => {
                self.artifact.set_offline_device(None);
                self.artifact.set_error(Some(err.to_string()));
            }
        }
        self.tell_artifact();
    }

    pub(super) fn finish_artifact_event(
        &mut self,
        generation: u64,
        gateway: DeviceId,
        artifact: ArtifactId,
        event: ArtifactEvent,
    ) {
        if self.artifact.follow_generation() != generation
            || self.artifact.active().map(|(_, id)| id) != Some(artifact)
        {
            return;
        }
        let is_deleted = matches!(event, ArtifactEvent::Deleted);
        let prev_owner = self
            .board
            .artifacts()
            .entry(gateway, artifact)
            .and_then(|e| e.summary.as_ref())
            .map(|s| (s.owner, s.ownership_generation));
        let next_owner = match &event {
            ArtifactEvent::VersionUpdated { summary } => {
                Some((summary.owner, summary.ownership_generation))
            }
            _ => None,
        };
        let owner_changed = prev_owner.zip(next_owner).is_some_and(|(a, b)| a != b);
        let delta = match self
            .board
            .artifacts_mut()
            .apply_event(gateway, artifact, generation, event)
        {
            ApplyEventResult::Applied(delta) => delta,
            ApplyEventResult::StaleSubscription | ApplyEventResult::Ignored => return,
        };
        if delta.deleted || is_deleted {
            self.clear_active_eval_for_reload(artifact, "artifact deleted");
            self.artifact.set_deleted(true);
            self.tell_artifact();
            return;
        }
        if owner_changed {
            self.clear_active_eval_for_reload(artifact, "artifact moved");
        }
        if delta.reload_content {
            self.fetch_artifact();
        } else if delta.state_changed {
            self.artifact.push_state(gateway, &self.board);
        }
        self.tell_artifact();
    }

    pub(super) fn finish_artifact_mutation(
        &mut self,
        gateway: DeviceId,
        artifact: ArtifactId,
        op_id: String,
        outcome: Result<StateMutationOutcome, ClientError>,
    ) {
        self.artifact.set_draining(false);
        let continue_draining = match outcome {
            Ok(outcome) => {
                let is_conflict = matches!(outcome, StateMutationOutcome::Conflict { .. });
                self.board
                    .artifacts_mut()
                    .finish_mutation_outcome(gateway, artifact, &op_id, outcome);
                !is_conflict
            }
            Err(err) => {
                if err.is_no_answer() {
                    self.board
                        .artifacts_mut()
                        .finish_mutation_transport_error(gateway, artifact, &op_id);
                } else {
                    self.board.artifacts_mut().finish_mutation_rejected(
                        gateway,
                        artifact,
                        &op_id,
                        err.to_string(),
                    );
                }
                false
            }
        };
        if self.artifact.active().map(|(_, id)| id) == Some(artifact) {
            self.artifact.push_state(gateway, &self.board);
            self.tell_artifact();
            if continue_draining {
                self.drain_artifact_mutations();
            }
        }
    }

    pub(super) fn finish_artifact_managed(
        &mut self,
        generation: u64,
        artifact: ArtifactId,
        after: ArtifactManageAfter,
        res: Result<ArtifactSummary, ClientError>,
    ) {
        match res {
            Ok(summary) => {
                let reload = after == ArtifactManageAfter::Reload;
                match after {
                    ArtifactManageAfter::ToastArchived => {
                        self.toast_words(
                            meh_client::toasts::Kind::Done,
                            meh_client::toasts::Words {
                                what: format!("Archived {}", summary.name),
                                more: None,
                            },
                        );
                    }
                    ArtifactManageAfter::Toast(what) => {
                        self.toast_words(
                            meh_client::toasts::Kind::Done,
                            meh_client::toasts::Words { what, more: None },
                        );
                    }
                    ArtifactManageAfter::Moved {
                        toast,
                        previous_owner,
                        back_label,
                        was_sandboxed,
                        can_undo_owner,
                    } => {
                        let active = self.toasts_active();
                        let newly_tainted = !was_sandboxed && summary.is_sandboxed;
                        let what = if newly_tainted {
                            format!("{toast} (sandboxed)")
                        } else {
                            toast
                        };
                        let action = (can_undo_owner && !newly_tainted).then_some(
                            crate::toasts::ToastAction::UndoMoveArtifact {
                                artifact,
                                previous_owner,
                                expected_generation: summary.ownership_generation,
                                back_label,
                            },
                        );
                        if let Some(said) = self.toasts.add_with_action(
                            meh_client::toasts::Kind::Done,
                            meh_client::toasts::Words { what, more: None },
                            action,
                            Instant::now(),
                            active,
                        ) {
                            self.tell(said);
                        }
                    }
                    ArtifactManageAfter::None | ArtifactManageAfter::Reload => {}
                }
                if reload
                    && self.artifact.generation() == generation
                    && self.artifact.active().map(|(_, id)| id) == Some(artifact)
                {
                    self.artifact.set_preview(None);
                    self.fetch_artifact();
                } else {
                    self.tell_artifact();
                }
            }
            Err(err) => {
                self.toast_cant(&err.to_string());
            }
        }
    }

    pub(super) fn list_artifact_versions(&mut self) {
        let Some((_, artifact)) = self.artifact.active() else {
            return;
        };
        let Some(link) = self.board.link.clone() else {
            self.artifact
                .set_versions_error("Not connected to gateway".to_owned());
            self.tell_artifact();
            return;
        };
        let generation = self.artifact.generation();
        self.artifact.set_versions_loading(true);
        self.tell_artifact();
        let done = self.done.clone();
        let handle = self
            .runtime
            .spawn(async move {
                let res = link.tell(ListArtifactVersions { artifact }).await;
                let _ = done.send(Done::ArtifactVersionsLoaded(generation, artifact, res));
            })
            .abort_handle();
        self.artifact.set_versions_abort(Some(handle));
    }

    pub(super) fn finish_artifact_versions(
        &mut self,
        generation: u64,
        artifact: ArtifactId,
        res: Result<ListArtifactVersionsReply, ClientError>,
    ) {
        if self.artifact.generation() != generation
            || self.artifact.active().map(|(_, id)| id) != Some(artifact)
        {
            return;
        }
        match res {
            Ok(reply) => self.artifact.set_versions(reply.versions),
            Err(err) => self.artifact.set_versions_error(err.to_string()),
        }
        self.tell_artifact();
    }

    pub(super) fn preview_artifact_version(&mut self, version: Option<u64>) {
        let Some((_, artifact)) = self.artifact.active() else {
            return;
        };
        let Some(version) = version else {
            self.artifact.set_preview_abort(None);
            self.artifact.set_preview(None);
            if let Some(gateway) = self.board.link.as_ref().map(|l| l.paired().gateway) {
                self.artifact
                    .sync_host(gateway, &mut self.board, &self.look);
            }
            self.push_artifact_inspect_state();
            self.tell_artifact();
            return;
        };
        let Some(link) = self.board.link.clone() else {
            self.toast_cant("Not connected to gateway");
            return;
        };
        let gateway = link.paired().gateway;
        let known_hashes = self.board.artifacts().known_hashes_for(gateway, artifact);
        let generation = self.artifact.generation();
        self.clear_active_eval_for_reload(artifact, "user opened version preview");
        self.artifact.set_preview_loading(Some(version));
        self.tell_artifact();
        let done = self.done.clone();
        let handle = self
            .runtime
            .spawn(async move {
                let res = link
                    .tell(ReadArtifact {
                        artifact,
                        version: Some(version),
                        known_state_rev: None,
                        known_hashes,
                    })
                    .await;
                let _ = done.send(Done::ArtifactPreviewLoaded(
                    generation, gateway, artifact, version, res,
                ));
            })
            .abort_handle();
        self.artifact.set_preview_abort(Some(handle));
    }

    pub(super) fn finish_artifact_preview(
        &mut self,
        generation: u64,
        gateway: DeviceId,
        artifact: ArtifactId,
        version: u64,
        res: Result<ReadArtifactReply, ClientError>,
    ) {
        if self.artifact.generation() != generation
            || self.artifact.active().map(|(_, id)| id) != Some(artifact)
            || self.artifact.preview_loading() != Some(version)
        {
            return;
        }
        self.artifact.set_preview_loading(None);
        match res {
            Ok(reply) => {
                let store = self.board.artifacts_mut();
                let Some(files) = store.preview_files_from_reply(&reply) else {
                    self.toast_cant("Couldn't load files for that version");
                    self.tell_artifact();
                    return;
                };
                let state = if let Some(checkpoint) = &reply.checkpoint_state {
                    checkpoint.clone()
                } else if let Some(entry) = store.entry(gateway, artifact)
                    && entry.confirmed_schema_version == reply.version.state_schema_version
                {
                    entry.confirmed_state.clone()
                } else {
                    json!({})
                };
                self.artifact.set_preview(Some(
                    crate::panel::artifact_view::MobileArtifactPreview {
                        version: reply.version,
                        files,
                        state,
                    },
                ));
                self.artifact
                    .mount_preview(gateway, reply.summary, &self.look);
                self.push_artifact_inspect_state();
            }
            Err(err) => {
                self.toast_cant(&err.to_string());
            }
        }
        self.tell_artifact();
    }

    pub(super) fn read_artifact_source(&mut self) {
        let Some((_, artifact)) = self.artifact.active() else {
            return;
        };
        let files = if let Some(preview) = self.artifact.preview() {
            Some(preview.files.clone())
        } else if let Some(gateway) = self.board.link.as_ref().map(|l| l.paired().gateway) {
            self.board.artifacts_mut().bundle_files(gateway, artifact)
        } else {
            None
        };
        let list: Vec<Value> = files
            .unwrap_or_default()
            .into_iter()
            .map(|(name, bytes)| {
                json!({
                    "name": name,
                    "content": String::from_utf8_lossy(&bytes).into_owned(),
                })
            })
            .collect();
        self.tell(json!({
            "heard": "artifact_source",
            "artifact": artifact,
            "files": list,
        }));
    }

    pub(super) fn export_artifact_html(&mut self, include_state: bool) {
        let Some((_, artifact)) = self.artifact.active() else {
            return;
        };
        let Some(gateway) = self.board.link.as_ref().map(|l| l.paired().gateway) else {
            self.toast_cant("Not connected to gateway");
            return;
        };
        let summary = self
            .board
            .artifacts()
            .entry(gateway, artifact)
            .and_then(|e| e.summary.clone())
            .or_else(|| self.board.index.artifacts.get(&artifact).cloned());
        let Some(summary) = summary else {
            self.toast_cant("Artifact is still loading");
            return;
        };
        let (files, state) = if let Some(preview) = self.artifact.preview() {
            (preview.files.clone(), preview.state.clone())
        } else {
            let store = self.board.artifacts_mut();
            let Some(files) = store.bundle_files(gateway, artifact) else {
                self.toast_cant("Artifact files are not loaded yet");
                return;
            };
            let state = store
                .entry(gateway, artifact)
                .map(|e| e.optimistic_state())
                .unwrap_or_else(|| json!({}));
            (files, state)
        };
        let html = meh_client::artifact_store::export_artifact_html(
            &summary,
            &files,
            include_state.then_some(&state),
        );
        let safe_name: String = summary
            .name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let trimmed = safe_name.trim();
        let filename = if trimmed.is_empty() {
            "artifact.html".to_owned()
        } else {
            format!("{trimmed}.html")
        };
        let dir = self.home.join("downloads");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(&filename);
        match std::fs::write(&path, html.as_bytes()) {
            Ok(()) => {
                self.tell(json!({
                    "heard": "save",
                    "path": path.to_string_lossy(),
                }));
            }
            Err(err) => {
                self.toast_cant(&format!("Couldn't export {filename}: {err}"));
            }
        }
    }

    pub(super) fn delete_active_artifact(&mut self) {
        let Some((_, artifact)) = self.artifact.active() else {
            return;
        };
        let Some(link) = self.board.link.clone() else {
            self.toast_cant("Not connected to gateway");
            return;
        };
        let generation = self.artifact.generation();
        let done = self.done.clone();
        self.runtime.spawn(async move {
            let res = link.tell(DeleteArtifact { artifact }).await;
            let _ = done.send(Done::ArtifactDeleted(generation, artifact, res));
        });
    }

    pub(super) fn finish_artifact_deleted(
        &mut self,
        generation: u64,
        artifact: ArtifactId,
        res: Result<(), ClientError>,
    ) {
        match res {
            Ok(()) => {
                if self.artifact.generation() == generation
                    && self.artifact.active().map(|(_, id)| id) == Some(artifact)
                {
                    self.artifact.set_deleted(true);
                    self.tell_artifact();
                }
            }
            Err(err) => {
                self.toast_cant(&err.to_string());
            }
        }
    }

    pub(super) fn resolve_artifact_conflict(&mut self, retry_mine: bool) {
        let Some((_, artifact)) = self.artifact.active() else {
            return;
        };
        let Some(gateway) = self.board.link.as_ref().map(|l| l.paired().gateway) else {
            return;
        };
        if retry_mine {
            if let Err(why) = self
                .board
                .artifacts_mut()
                .resolve_retry_mine(gateway, artifact)
            {
                self.toast_cant(&why);
                return;
            }
            self.artifact.push_state(gateway, &self.board);
            self.drain_artifact_mutations();
        } else {
            self.board
                .artifacts_mut()
                .resolve_use_latest(gateway, artifact);
            self.artifact.push_state(gateway, &self.board);
        }
        self.tell_artifact();
    }

    pub(super) fn reload_artifact(&mut self) {
        if let Some((_, artifact)) = self.artifact.active() {
            self.clear_active_eval_for_reload(artifact, "artifact reloaded by user");
        }
        self.artifact.reload();
        self.fetch_artifact();
        self.follow_artifact();
    }

    pub(super) fn archive_artifact_by_id(&mut self, artifact: ArtifactId) {
        let Some(link) = self.board.link.clone() else {
            self.toast_cant("Not connected to gateway");
            return;
        };
        let generation = self.artifact.generation();
        let done = self.done.clone();
        self.runtime.spawn(async move {
            let res = link
                .tell(ManageArtifact {
                    artifact,
                    action: ManageArtifactAction::Archive,
                })
                .await;
            let _ = done.send(Done::ArtifactManaged(
                generation,
                artifact,
                ArtifactManageAfter::ToastArchived,
                res,
            ));
        });
    }

    pub(super) fn rename_artifact(&mut self, artifact: ArtifactId, name: String) {
        if !self.can_operate() {
            self.toast_cant("You don't have permission to rename artifacts.");
            return;
        }
        let clean = match meh_proto::artifact::normalize_name(&name) {
            Ok(clean) => clean,
            Err(why) => {
                self.toast_cant(&why);
                return;
            }
        };
        if self
            .board
            .index
            .artifacts
            .get(&artifact)
            .is_some_and(|summary| summary.name == clean)
        {
            return;
        }
        let Some(link) = self.board.link.clone() else {
            self.toast_cant("Not connected to gateway");
            return;
        };
        let generation = self.artifact.generation();
        let done = self.done.clone();
        self.runtime.spawn(async move {
            let res = link
                .tell(ManageArtifact {
                    artifact,
                    action: ManageArtifactAction::Rename {
                        name: clean,
                        icon: None,
                    },
                })
                .await;
            let _ = done.send(Done::ArtifactManaged(
                generation,
                artifact,
                ArtifactManageAfter::None,
                res,
            ));
        });
    }

    pub(super) fn run_toast_action(&mut self, action: crate::toasts::ToastAction) {
        let Some(link) = self.board.link.clone() else {
            return;
        };
        match action {
            crate::toasts::ToastAction::UndoMoveArtifact {
                artifact,
                previous_owner,
                expected_generation,
                back_label,
            } => {
                let generation = self.artifact.generation();
                let done = self.done.clone();
                self.runtime.spawn(async move {
                    let res = link
                        .tell(ManageArtifact {
                            artifact,
                            action: ManageArtifactAction::Move {
                                thread: previous_owner,
                                expected_generation,
                            },
                        })
                        .await;
                    let _ = done.send(Done::ArtifactManaged(
                        generation,
                        artifact,
                        ArtifactManageAfter::Toast(back_label),
                        res,
                    ));
                });
            }
        }
    }

    pub(super) fn manage_artifact(
        &mut self,
        action: &str,
        version: Option<u64>,
        expected_version: Option<u64>,
        expected_state_rev: Option<u64>,
        target_thread: Option<ThreadId>,
        expected_generation: Option<u64>,
    ) {
        let Some((_, artifact)) = self.artifact.active() else {
            return;
        };
        let Some(link) = self.board.link.clone() else {
            return;
        };
        let parsed = match action {
            "archive" => Some((
                ManageArtifactAction::Archive,
                ArtifactManageAfter::ToastArchived,
            )),
            "restore_archived" => Some((
                ManageArtifactAction::RestoreArchived,
                ArtifactManageAfter::Reload,
            )),
            "restore_version" => version.zip(expected_version).map(|(version, expected)| {
                (
                    ManageArtifactAction::RestoreVersion {
                        version,
                        expected_version: expected,
                    },
                    ArtifactManageAfter::Reload,
                )
            }),
            "restore_checkpoint" => {
                let guards = version.zip(expected_version).zip(expected_state_rev);
                guards.map(|((version, expected_version), expected_state_rev)| {
                    (
                        ManageArtifactAction::RestoreCheckpoint {
                            version,
                            expected_version,
                            expected_state_rev,
                        },
                        ArtifactManageAfter::Reload,
                    )
                })
            }
            "move" => target_thread.and_then(|target| {
                let summary = self.board.index.artifacts.get(&artifact)?;
                let expected = expected_generation.unwrap_or(summary.ownership_generation);
                let previous_owner = summary.owner;
                let was_sandboxed = summary.is_sandboxed;
                let can_undo_owner = meh_link::api::artifacts::is_eligible_move_root(
                    &self.board.index,
                    previous_owner,
                );
                let toast = meh_client::artifact_store::moved_toast(&self.board.index, target);
                let prev_name = meh_client::artifact_store::owner_display_name(
                    &self.board.index,
                    previous_owner,
                );
                Some((
                    ManageArtifactAction::Move {
                        thread: target,
                        expected_generation: expected,
                    },
                    ArtifactManageAfter::Moved {
                        toast,
                        previous_owner,
                        back_label: format!("Moved back to {prev_name}"),
                        was_sandboxed,
                        can_undo_owner,
                    },
                ))
            }),
            _ => None,
        };
        let Some((manage_action, after)) = parsed else {
            return;
        };
        let generation = self.artifact.generation();
        let done = self.done.clone();
        self.runtime.spawn(async move {
            let res = link
                .tell(ManageArtifact {
                    artifact,
                    action: manage_action,
                })
                .await;
            let _ = done.send(Done::ArtifactManaged(generation, artifact, after, res));
        });
    }

    pub(super) fn handle_artifact_message(
        &mut self,
        said: &Value,
        attaching_new: bool,
        attaching_thread: bool,
    ) {
        let Some(action) = self.artifact.handle_message(said) else {
            return;
        };
        let Some((thread, artifact)) = self.artifact.active() else {
            return;
        };
        match action {
            ArtifactAction::Loaded => {
                if self.artifact.clear_stale_pending_confirmation() {
                    self.tell(json!({"heard": "confirm_artifact_action"}));
                }
                if self.artifact.active_eval().is_some() && self.artifact.active_eval_id().is_none()
                {
                    self.clear_active_eval_for_reload(
                        artifact,
                        "artifact updated while inspecting",
                    );
                }
                self.push_artifact_inspect_state();
                self.tell_artifact();
            }
            ArtifactAction::EvalFinished { eval_id, reply } => {
                let wants_screenshot = self
                    .artifact
                    .active_eval()
                    .is_some_and(|a| a.eval_id == eval_id && a.wants_screenshot);
                if wants_screenshot && let ClientEvalReply::Ok { value, .. } = reply {
                    self.artifact.begin_capture();
                    if let Some(active) = self.artifact.active_eval_mut() {
                        active.pending_value = Some(value);
                    }
                    self.tell(json!({"heard": "snapshot_artifact", "eval_id": eval_id}));
                    return;
                }
                self.artifact.set_eval_timeout_abort(None);
                if self
                    .artifact
                    .active_eval()
                    .is_some_and(|active| active.eval_id == eval_id)
                {
                    self.artifact.set_active_eval(None);
                }
                self.send_artifact_eval_reply(artifact, eval_id, reply);
                self.tell_artifact();
            }
            ArtifactAction::StateMutate {
                request: req,
                artifact: target,
                ops,
            } => {
                if self.artifact.is_previewing() {
                    self.artifact
                        .reject_request(req, "Previewing an older version (read-only)");
                    return;
                }
                if let Some(device) = self.artifact.offline_device().map(str::to_owned) {
                    self.artifact.reject_request(
                        req,
                        &format!("{device} is offline — cached snapshot is read-only"),
                    );
                    return;
                }
                if target != artifact {
                    self.artifact.reject_request(req, "Artifact mismatch");
                    return;
                }
                let Some(gateway) = self.board.link.as_ref().map(|l| l.paired().gateway) else {
                    self.artifact
                        .reject_request(req, "Not connected to gateway");
                    return;
                };
                match self
                    .board
                    .artifacts_mut()
                    .enqueue_mutation(gateway, artifact, ops)
                {
                    Ok(()) => {
                        if let Some(entry) = self.board.artifacts().entry(gateway, artifact) {
                            self.artifact.resolve_state(
                                req,
                                entry.optimistic_state(),
                                entry.confirmed_rev,
                                entry.confirmed_schema_version,
                                entry.pending.len(),
                                entry.conflict().is_some(),
                            );
                        } else {
                            self.artifact.resolve_ok(req);
                        }
                        self.drain_artifact_mutations();
                        self.tell_artifact();
                    }
                    Err(why) => {
                        self.artifact.reject_request(req, &why);
                    }
                }
            }
            ArtifactAction::PrefillComposer {
                request: req,
                artifact,
                name,
                text,
            } => {
                let _ = self.compose_from_artifact(
                    thread,
                    artifact,
                    name,
                    meh_client::artifact_compose::ArtifactComposeAction::Send { text },
                    Some(req),
                    attaching_new,
                    attaching_thread,
                );
            }
            ArtifactAction::Copy { request: req, text } => {
                self.tell(json!({"heard": "copy", "text": text}));
                self.artifact.resolve_ok(req);
            }
            ArtifactAction::Query {
                request: req,
                query,
            } => {
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                let result = self
                    .board
                    .index
                    .artifacts
                    .get(&artifact)
                    .cloned()
                    .map(|summary| {
                        let ctx = meh_client::artifact_queries::context_from_index(
                            &self.board.index,
                            summary,
                            thread,
                        );
                        meh_client::artifact_queries::run_query(
                            &self.board.index,
                            &ctx,
                            &query,
                            now_ms,
                        )
                    });
                match result {
                    Some(data) => self.artifact.resolve_topic(req, data),
                    None => self
                        .artifact
                        .reject_request(req, "Artifact metadata is not loaded"),
                }
            }
            ArtifactAction::Subscribed { .. } => {
                self.push_artifact_subscriptions();
            }
            ArtifactAction::OpenThread {
                request: req,
                thread: target,
            } => {
                if self.board.index.threads.contains_key(&target) {
                    self.tell(json!({"heard": "go", "thread": target}));
                    self.artifact.resolve_ok(req);
                } else {
                    self.artifact.reject_request(req, "Thread not found");
                }
            }
            ArtifactAction::OpenArtifact {
                request: req,
                artifact: target,
            } => {
                if let Some(summary) = self.board.index.artifacts.get(&target).cloned() {
                    let icon = summary
                        .icon
                        .clone()
                        .unwrap_or_else(|| "layout-grid".to_owned());
                    if let Some(t) = thread {
                        self.tell(json!({
                            "heard": "open_panel",
                            "thread": t,
                            "artifact": target,
                            "name": summary.name,
                            "icon": icon,
                        }));
                    } else {
                        self.tell(json!({
                            "heard": "go_artifact",
                            "artifact": target,
                            "name": summary.name,
                        }));
                    }
                    self.artifact.resolve_ok(req);
                } else {
                    self.artifact.reject_request(req, "Artifact not found");
                }
            }
            ArtifactAction::OpenFile {
                request: req,
                path,
                line,
            } => {
                let target_thread = thread.or_else(|| {
                    let summary = self.board.index.artifacts.get(&artifact)?;
                    let owner = meh_link::api::artifacts::root_of(&self.board.index, summary.owner);
                    self.board
                        .index
                        .threads
                        .contains_key(&owner)
                        .then_some(owner)
                });
                let target_path = match line {
                    Some(n) => format!("{path}:{n}"),
                    None => path,
                };
                match (self.board.link.clone(), target_thread) {
                    (Some(link), Some(t)) => {
                        self.opens_file(
                            &link,
                            meh_client::files::Linked {
                                thread: t,
                                path: target_path,
                            },
                        );
                        self.artifact.resolve_ok(req);
                    }
                    _ => self
                        .artifact
                        .reject_request(req, "No thread context to open file"),
                }
            }
            ArtifactAction::OpenLink { request: req, url } => {
                if let Some(ask) = self.artifact.confirm_link(req, url) {
                    self.tell(ask);
                }
            }
            ArtifactAction::Toast {
                request: req,
                message,
            } => {
                self.toast_words(
                    meh_client::toasts::Kind::Done,
                    meh_client::toasts::Words {
                        what: message,
                        more: None,
                    },
                );
                self.artifact.resolve_ok(req);
            }
            ArtifactAction::Download {
                request: req,
                name,
                bytes,
                ..
            } => {
                let dir = self.home.join("downloads");
                let _ = std::fs::create_dir_all(&dir);
                let path = dir.join(&name);
                match std::fs::write(&path, &bytes) {
                    Ok(()) => {
                        self.tell(json!({
                            "heard": "save",
                            "path": path.to_string_lossy(),
                        }));
                        self.artifact.resolve_ok(req);
                    }
                    Err(err) => {
                        let why = format!("Couldn't save {name}: {err}");
                        self.artifact.reject_request(req, &why);
                        self.toast_cant(&why);
                    }
                }
            }
            ArtifactAction::ReportDiagnostic {
                artifact,
                version,
                message,
                source,
                line,
            } => {
                if self.artifact.is_previewing() {
                    return;
                }
                if let Some(link) = self.board.link.clone() {
                    self.runtime.spawn(async move {
                        let _ = link
                            .tell(ReportArtifactDiagnostic {
                                artifact,
                                version,
                                message,
                                source,
                                line,
                            })
                            .await;
                    });
                }
            }
            ArtifactAction::KeyDown { .. }
            | ArtifactAction::KeyUp(_)
            | ArtifactAction::CoverPressed
            | ArtifactAction::PointerDown => {}
        }
    }

    pub(super) fn answer_artifact_confirmation(&mut self, number: u64, yes: bool) {
        use crate::panel::artifact_view::PendingArtifactConfirmation;
        let Some((pending, confirmed)) = self.artifact.answer_confirmation(number, yes) else {
            return;
        };
        match pending {
            PendingArtifactConfirmation::OpenLink { req, url } => {
                if confirmed && self.artifact.is_request_current(req) {
                    self.open_link(&url);
                    self.artifact.resolve_ok(req);
                } else {
                    self.artifact.reject_request(req, "Cancelled");
                }
            }
            PendingArtifactConfirmation::ReplaceNewDraft {
                req,
                target,
                effect,
            } => {
                let current = req.is_none_or(|r| self.artifact.is_request_current(r));
                if confirmed && current {
                    self.apply_new_thread_artifact_compose(target, effect, true);
                    if let Some(r) = req {
                        self.artifact.resolve_ok(r);
                    }
                } else if let Some(r) = req {
                    self.artifact.reject_request(r, "Cancelled");
                }
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "dispatches shared artifact compose plan"
    )]
    pub(super) fn compose_from_artifact(
        &mut self,
        current_thread: Option<ThreadId>,
        artifact: ArtifactId,
        name: String,
        action: meh_client::artifact_compose::ArtifactComposeAction,
        req: Option<meh_client::artifact_host::ArtifactRequestRef>,
        attaching_new: bool,
        attaching_thread: bool,
    ) -> Result<(), &'static str> {
        use meh_client::artifact_compose::{ComposePlan, ThreadEffect};
        let plan = meh_client::artifact_compose::plan(
            &self.board.index,
            self.board.drafts(),
            self.can_operate(),
            current_thread,
            artifact,
            &name,
            action,
            |of| {
                self.arriving.contains_key(of)
                    || (matches!(of, Of::New) && attaching_new)
                    || (attaching_thread
                        && current_thread.is_some_and(|t| matches!(of, Of::Thread(id) if *id == t)))
            },
        );
        match plan {
            ComposePlan::Refused { reason } => {
                self.toast_cant(reason);
                if let Some(req) = req {
                    self.artifact.reject_request(req, reason);
                }
                Err(reason)
            }
            ComposePlan::Thread {
                thread,
                open_artifact,
                effect,
            } => {
                let of = Of::Thread(thread);
                match effect {
                    ThreadEffect::SetReply(reply_to) => {
                        self.board
                            .set_reply_to_with_snapshot(&of, Some(reply_to), None);
                        self.tell(drafts::reply_to_from(&self.board, &of, true));
                    }
                    ThreadEffect::FocusOnly => {
                        self.tell(drafts::artifact_origin(&self.board, &of, true));
                    }
                    ThreadEffect::Prefill { origin, text } => {
                        self.board.prefill_artifact_message(&of, origin, &text);
                        let full_text = self.board.drafts().text(&of).to_owned();
                        self.tell_each(drafts::replaced_focused(&self.board, &of, &full_text));
                        self.tell(drafts::artifact_origin(&self.board, &of, true));
                    }
                }
                if open_artifact || current_thread != Some(thread) {
                    self.tell(json!({"heard": "go", "thread": thread}));
                }
                if let Some(req) = req {
                    self.artifact.resolve_ok(req);
                }
                Ok(())
            }
            ComposePlan::NewThread { target, effect } => {
                self.apply_new_thread_artifact_compose(target, effect, false);
                if let Some(req) = req {
                    self.artifact.resolve_ok(req);
                }
                Ok(())
            }
            ComposePlan::ConfirmReplaceNew { target, effect } => {
                if let Some(ask) = self.artifact.confirm_replace_new_draft(req, target, effect) {
                    self.tell(ask);
                }
                Ok(())
            }
        }
    }

    fn apply_new_thread_artifact_compose(
        &mut self,
        target: Option<meh_proto::thread::ThreadTarget>,
        effect: meh_client::artifact_compose::NewThreadEffect,
        replace: bool,
    ) {
        use meh_client::artifact_compose::NewThreadEffect;
        let of = Of::New;
        match effect {
            NewThreadEffect::Mention { text } => {
                *self.draft_generations.entry(Of::New).or_default() += 1;
                self.board.replace_prompt(&text, None, target.is_none());
                let full_text = self.board.drafts().text(&of).to_owned();
                self.tell_each(drafts::replaced_focused(&self.board, &of, &full_text));
            }
            NewThreadEffect::Prefill {
                origin,
                text,
                append_if_same,
            } => {
                if replace || !append_if_same {
                    *self.draft_generations.entry(Of::New).or_default() += 1;
                    self.board
                        .replace_artifact_message(&of, origin, &text, target.is_none());
                } else {
                    self.board.prefill_artifact_message(&of, origin, &text);
                }
                let full_text = self.board.drafts().text(&of).to_owned();
                self.tell_each(drafts::replaced_focused(&self.board, &of, &full_text));
                self.tell(drafts::artifact_origin(&self.board, &of, true));
            }
        }
        match target {
            Some(t) => self.starting.go_to(&self.board.index, t),
            None => self.starting.choose_project(),
        }
        self.flush();
        let proj = target
            .and_then(|t| t.project())
            .map(|p| p.to_string())
            .unwrap_or_default();
        self.tell(json!({"heard": "start_over", "project": proj}));
    }

    pub(super) fn push_artifact_subscriptions(&mut self) {
        let Some((thread, artifact)) = self.artifact.active() else {
            return;
        };
        let topics = self.artifact.subscribed_topics();
        if topics.is_empty() {
            return;
        }
        let Some(summary) = self.board.index.artifacts.get(&artifact).cloned() else {
            return;
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let ctx =
            meh_client::artifact_queries::context_from_index(&self.board.index, summary, thread);
        for topic in topics {
            let data = meh_client::artifact_queries::query_topic_default(
                &self.board.index,
                &ctx,
                topic,
                now_ms,
            );
            self.artifact.push_topic(topic, data);
        }
    }

    pub(super) fn send_artifact_message(
        &mut self,
        id: Option<u64>,
        thread: Option<ThreadId>,
        artifact: ArtifactId,
        name: String,
        text: String,
        from_prompt: bool,
    ) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return self.reply(id, Err("Message cannot be empty".into()));
        }
        let Some(thread) = thread else {
            let outcome = self.compose_from_artifact(
                None,
                artifact,
                name,
                meh_client::artifact_compose::ArtifactComposeAction::Send {
                    text: trimmed.to_owned(),
                },
                None,
                false,
                false,
            );
            return match outcome {
                Ok(()) => self.reply(id, Ok(json!({}))),
                Err(why) => self.reply(id, Err(why.into())),
            };
        };
        let origin = ArtifactMessageOrigin { artifact, name };
        let of = Of::Thread(thread);
        let (final_origin, draft_origin) = if from_prompt {
            (origin, None)
        } else {
            let final_origin = self
                .board
                .drafts()
                .artifact_origin(&of)
                .cloned()
                .unwrap_or(origin);
            let draft_origin = self
                .board
                .drafts()
                .written(&of, trimmed, &[])
                .ok()
                .and_then(|written| written.origin);
            (final_origin, draft_origin)
        };
        let sent = self.page.write_artifact_message(
            &mut self.board,
            thread,
            final_origin,
            trimmed,
            draft_origin,
            true,
        );
        if sent.is_none() {
            return self.reply(id, Err("Couldn't send message".into()));
        }
        if !from_prompt {
            self.tell_each(drafts::taken(&self.board, &of, trimmed));
        }
        self.dirty = true;
        self.reply(id, Ok(Value::Null));
    }
}

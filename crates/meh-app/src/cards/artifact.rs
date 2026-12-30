use super::{CardEvent, CardMenuLine, OpenCard, OpenCardArgs, RenderCardCtx, WebSurface, watch};
use crate::{
    app_state::AppState,
    artifact_view::{ArtifactFrame, ArtifactView, ArtifactViewEvent},
    shell::Shell,
    theme::{button_ground, button_pointed_at, look},
    ui,
    ui_inspector::Named as _,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    artifact_host::{ArtifactAction, ArtifactRequestRef, ArtifactViewInput},
    artifact_queries::{context_from_index, query_topic_default, run_query},
    artifact_store::ApplyEventResult,
    link::{ArtifactInspectState, new_artifact_frame_id},
};
use meh_link::api::artifacts::{
    ArtifactEvent, ArtifactInspectEvent, ClaimArtifactEval, ClientEvalReply, MAX_EVAL_TIMEOUT_MS,
    ManageArtifact, ManageArtifactAction, MutateArtifactState, ReadArtifact, ReplyArtifactEval,
    ReportArtifactDiagnostic, UpdateArtifactFrame,
};
use meh_proto::{
    artifact::{ArtifactMessageOrigin, ArtifactScope, ArtifactSummary, StateMutationOutcome},
    id::{ArtifactId, DeviceId, ThreadId},
};
use std::{rc::Rc, time::Duration};
use tokio::sync::watch;

const MENU_SPOT: &str = "artifact-menu";

struct ActiveEval {
    eval_id: String,
    agent_name: Option<String>,
    wants_screenshot: bool,
    ran_script: bool,
}

struct ArtifactCardView {
    thread: Option<ThreadId>,
    artifact: ArtifactId,
    hub: Entity<AppState>,
    view: Entity<ArtifactView>,
    _view_sub: [Subscription; 2],
    is_shown: bool,
    in_tab: bool,
    loading: bool,
    deleted: bool,
    error: Option<String>,
    draining: bool,
    loaded_version: Option<u64>,
    fetch_seq: u64,
    last_palette: Option<meh_client::theme::ThemePalette>,
    last_pushed_state_gen: Option<u64>,
    last_pushed_topics_gen: Option<u64>,
    last_pushed_sandboxed: Option<bool>,
    drain_retries: u32,
    subscription: Option<(DeviceId, u64)>,
    frame_id: String,
    eval_allowed: bool,
    inspect_seq: u64,
    inspect_state: watch::Sender<ArtifactInspectState>,
    active_eval: Option<ActiveEval>,
    _fetch_task: Option<Task<()>>,
    _follow_task: Option<Task<()>>,
    _inspect_task: Option<Task<()>>,
    _eval_timeout_task: Option<Task<()>>,
    _eval_snapshot_task: Option<Task<()>>,
    _drain_task: Option<Task<()>>,
    _drain_retry_task: Option<Task<()>>,
}

impl EventEmitter<CardEvent> for ArtifactCardView {}

impl ArtifactCardView {
    fn new(
        thread: Option<ThreadId>,
        artifact: ArtifactId,
        args: OpenCardArgs<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let view = ArtifactView::new(!args.in_tab, cx);
        let view_events = cx.subscribe_in(&view, window, |this, _, event, window, cx| {
            let ArtifactViewEvent::Action { frame, action } = event;
            this.handle_action(frame.clone(), action.clone(), window, cx);
        });
        let view_changed = cx.observe(&view, |_, _, cx| cx.notify());
        cx.on_release(|this, cx| {
            this.draining = false;
            this._drain_task = None;
            if let Some((gateway, sub_id)) = this.subscription.take() {
                this.hub.update(cx, |hub, _| {
                    hub.board
                        .artifacts_mut()
                        .unsubscribe(gateway, this.artifact, sub_id);
                });
            }
        })
        .detach();
        cx.observe_in(&args.hub, window, |this, _, window, cx| {
            if !this.is_shown {
                return;
            }
            this.sync_theme(cx);
            let indexed = this
                .hub
                .read(cx)
                .index
                .artifacts
                .get(&this.artifact)
                .cloned();
            if let Some(summary) = indexed {
                let sandbox_changed = this.last_pushed_sandboxed != Some(summary.is_sandboxed);
                if this
                    .loaded_version
                    .is_some_and(|v| v != summary.latest_version)
                    && !this.loading
                {
                    this.fetch(window, cx);
                } else {
                    if sandbox_changed {
                        this.last_pushed_sandboxed = Some(summary.is_sandboxed);
                        this.view.update(cx, |view, cx| {
                            view.with_host(cx, |host| host.update_summary(summary));
                        });
                    }
                    this.push_state_to_host(cx);
                }
            } else {
                this.push_state_to_host(cx);
            }
            this.push_subscribed_topics(false, cx);
        })
        .detach();
        let eval_allowed = !args.hub.read(cx).board.artifacts().is_eval_paused(artifact);
        let (inspect_state, _) = watch::channel(ArtifactInspectState {
            version: 0,
            visible: false,
            eval_allowed,
            seq: 0,
        });
        Self {
            thread,
            artifact,
            hub: args.hub,
            view,
            _view_sub: [view_events, view_changed],
            is_shown: false,
            in_tab: args.in_tab,
            loading: false,
            deleted: false,
            error: None,
            draining: false,
            loaded_version: None,
            fetch_seq: 0,
            last_palette: None,
            last_pushed_state_gen: None,
            last_pushed_topics_gen: None,
            last_pushed_sandboxed: None,
            drain_retries: 0,
            subscription: None,
            frame_id: new_artifact_frame_id("desk"),
            eval_allowed,
            inspect_seq: 0,
            inspect_state,
            active_eval: None,
            _fetch_task: None,
            _follow_task: None,
            _inspect_task: None,
            _eval_timeout_task: None,
            _eval_snapshot_task: None,
            _drain_task: None,
            _drain_retry_task: None,
        }
    }

    fn gateway_id(&self, cx: &App) -> Option<DeviceId> {
        self.hub
            .read(cx)
            .board
            .link
            .as_ref()
            .map(|link| link.paired().gateway)
    }

    fn summary(&self, cx: &App) -> Option<ArtifactSummary> {
        if let Some(gateway) = self.gateway_id(cx)
            && let Some(entry) = self
                .hub
                .read(cx)
                .board
                .artifacts()
                .entry(gateway, self.artifact)
            && let Some(summary) = &entry.summary
        {
            return Some(summary.clone());
        }
        self.hub
            .read(cx)
            .index
            .artifacts
            .get(&self.artifact)
            .cloned()
    }

    fn palette(&self, cx: &App) -> meh_client::theme::ThemePalette {
        let look = look(cx);
        if self.in_tab {
            look.its
        } else {
            look.on_panel().its
        }
    }

    fn sync_theme(&mut self, cx: &mut Context<Self>) {
        let palette = self.palette(cx);
        if self.last_palette == Some(palette) {
            return;
        }
        self.last_palette = Some(palette);
        self.view.update(cx, |view, cx| view.set_look(&palette, cx));
    }

    fn shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_shown {
            return;
        }
        self.is_shown = true;
        self.last_palette = None;
        self.last_pushed_state_gen = None;
        self.last_pushed_topics_gen = None;
        self.view.update(cx, |view, cx| view.resume(cx));
        self.sync_theme(cx);
        self.start_follow(window, cx);
        self.start_inspect(window, cx);
        if self.loaded_version.is_none() && !self.deleted {
            self.fetch(window, cx);
        } else {
            self.sync_host_from_store(window, cx);
            self.push_subscribed_topics(true, cx);
        }
        self.push_inspect_state(cx);
        self.drain_mutations(cx);
    }

    fn hidden(&mut self, cx: &mut Context<Self>) {
        if !self.is_shown {
            return;
        }
        self.is_shown = false;
        self._follow_task = None;
        self._inspect_task = None;
        self._eval_timeout_task = None;
        self._eval_snapshot_task = None;
        self._drain_task = None;
        self._drain_retry_task = None;
        self.draining = false;
        self.drain_retries = 0;
        if let Some(active) = self.active_eval.take() {
            self.view.update(cx, |view, cx| {
                view.end_capture(cx);
                view.cancel_eval(cx);
            });
            self.send_eval_reply(
                active.eval_id,
                ClientEvalReply::Indeterminate {
                    reason: "frame hidden while inspection was running".to_owned(),
                },
                cx,
            );
            if active.ran_script {
                self.view.update(cx, |view, cx| view.recreate_web(cx));
            }
        }
        self.inspect_seq = self.inspect_seq.saturating_add(1);
        self.inspect_state.send_replace(ArtifactInspectState {
            version: self.loaded_version.unwrap_or(0),
            visible: false,
            eval_allowed: self.eval_allowed,
            seq: self.inspect_seq,
        });
        if let Some((gateway, sub_id)) = self.subscription.take() {
            self.hub.update(cx, |hub, _| {
                hub.board
                    .artifacts_mut()
                    .unsubscribe(gateway, self.artifact, sub_id);
            });
        }
        self.view.update(cx, |view, cx| view.pause(cx));
    }

    fn reconnected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_shown {
            return;
        }
        self.start_follow(window, cx);
        self.start_inspect(window, cx);
        self.fetch(window, cx);
        self.drain_mutations(cx);
    }

    fn clear_active_eval_for_reload(&mut self, reason: &str, cx: &mut Context<Self>) {
        self._eval_timeout_task = None;
        self._eval_snapshot_task = None;
        if let Some(active) = self.active_eval.take() {
            self.view.update(cx, |view, cx| {
                view.end_capture(cx);
                view.cancel_eval(cx);
            });
            self.send_eval_reply(
                active.eval_id,
                ClientEvalReply::Indeterminate {
                    reason: reason.to_owned(),
                },
                cx,
            );
        }
    }

    fn current_inspect_state(&self, cx: &App) -> ArtifactInspectState {
        ArtifactInspectState {
            version: self
                .view
                .read(cx)
                .displayed_version(cx)
                .or(self.loaded_version)
                .unwrap_or(0),
            visible: self.is_shown && !self.deleted && self.view.read(cx).is_visible(cx),
            eval_allowed: self.eval_allowed,
            seq: self.inspect_seq,
        }
    }

    fn push_inspect_state(&mut self, cx: &mut Context<Self>) {
        self.inspect_seq = self.inspect_seq.saturating_add(1);
        let state = self.current_inspect_state(cx);
        self.inspect_state.send_replace(state);
        if !self.is_shown {
            return;
        }
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            return;
        };
        let req = UpdateArtifactFrame {
            artifact: self.artifact,
            frame_id: self.frame_id.clone(),
            seq: state.seq,
            version: state.version,
            visible: state.visible,
            eval_allowed: state.eval_allowed,
        };
        cx.spawn(async move |_, _| {
            let _ = link.tell(req).await;
        })
        .detach();
    }

    fn send_eval_reply(&self, eval_id: String, reply: ClientEvalReply, cx: &mut Context<Self>) {
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            return;
        };
        let req = ReplyArtifactEval {
            artifact: self.artifact,
            eval_id,
            frame_id: self.frame_id.clone(),
            reply,
        };
        cx.spawn(async move |_, _| {
            let _ = link.tell(req).await;
        })
        .detach();
    }

    fn start_inspect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            return;
        };
        let state = self.current_inspect_state(cx);
        self.inspect_state.send_replace(state);
        let rx = self.inspect_state.subscribe();
        let mut following =
            link.inspect_artifact(self.artifact, self.frame_id.clone(), self.thread, rx);
        self._inspect_task = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = following.news.recv().await {
                let keep_going = this.update_in(cx, |this, window, cx| {
                    this.handle_inspect_event(event, window, cx);
                    this.is_shown
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn handle_inspect_event(
        &mut self,
        event: ArtifactInspectEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ArtifactInspectEvent::EvalPending {
            eval_id,
            agent_name,
            ..
        } = event;
        if !self.eval_allowed
            || !self.is_shown
            || self.deleted
            || !self.view.read(cx).is_visible(cx)
            || self.active_eval.is_some()
        {
            return;
        }
        let Some(version) = self.loaded_version else {
            return;
        };
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            return;
        };
        let artifact = self.artifact;
        let frame_id = self.frame_id.clone();
        cx.spawn_in(window, async move |this, cx| {
            let claimed = link
                .tell(ClaimArtifactEval {
                    artifact,
                    eval_id: eval_id.clone(),
                    frame_id,
                    version,
                })
                .await;
            let Ok(reply) = claimed else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.eval_allowed || !this.is_shown || this.deleted {
                    this.send_eval_reply(eval_id, ClientEvalReply::StoppedByUser, cx);
                    return;
                }
                if this.loaded_version != Some(version) || !this.view.read(cx).is_visible(cx) {
                    this.send_eval_reply(
                        eval_id,
                        ClientEvalReply::Indeterminate {
                            reason: "frame reloaded or closed before script ran".to_owned(),
                        },
                        cx,
                    );
                    return;
                }
                let wait_ms = reply.remaining_ms.min(MAX_EVAL_TIMEOUT_MS);
                if wait_ms < 50 {
                    this.send_eval_reply(
                        eval_id,
                        ClientEvalReply::Indeterminate {
                            reason: "evaluation deadline expired before script ran".to_owned(),
                        },
                        cx,
                    );
                    return;
                }
                let start_timeout =
                    |this: &mut ArtifactCardView,
                     timed_eval: String,
                     window: &mut Window,
                     cx: &mut Context<ArtifactCardView>| {
                        this._eval_timeout_task =
                            Some(cx.spawn_in(window, async move |this, cx| {
                                cx.background_executor()
                                    .timer(Duration::from_millis(wait_ms))
                                    .await;
                                let _ = this.update_in(cx, |this, window, cx| {
                                    if this
                                        .active_eval
                                        .as_ref()
                                        .is_some_and(|a| a.eval_id == timed_eval)
                                    {
                                        let ran_script =
                                            this.active_eval.take().is_some_and(|a| a.ran_script);
                                        this._eval_snapshot_task = None;
                                        this.view.update(cx, |v, cx| {
                                            v.end_capture(cx);
                                            v.cancel_eval(cx);
                                        });
                                        this.send_eval_reply(
                                            timed_eval,
                                            ClientEvalReply::Indeterminate {
                                                reason: "frame timed out while running inspection"
                                                    .to_owned(),
                                            },
                                            cx,
                                        );
                                        if ran_script {
                                            this.view.update(cx, |v, cx| v.recreate_web(cx));
                                            this.sync_host_from_store(window, cx);
                                            this.push_inspect_state(cx);
                                        }
                                        cx.notify();
                                    }
                                });
                            }));
                    };
                if reply.script.trim().is_empty() && reply.screenshot {
                    this.active_eval = Some(ActiveEval {
                        eval_id: eval_id.clone(),
                        agent_name,
                        wants_screenshot: true,
                        ran_script: false,
                    });
                    start_timeout(this, eval_id.clone(), window, cx);
                    this.capture_eval_snapshot(eval_id, serde_json::Value::Null, window, cx);
                    cx.notify();
                    return;
                }
                match this.view.update(cx, |view, cx| {
                    view.start_eval(eval_id.clone(), reply.script, cx)
                }) {
                    Ok(()) => {
                        this.active_eval = Some(ActiveEval {
                            eval_id: eval_id.clone(),
                            agent_name,
                            wants_screenshot: reply.screenshot,
                            ran_script: true,
                        });
                        start_timeout(this, eval_id, window, cx);
                        cx.notify();
                    }
                    Err(why) => {
                        this.send_eval_reply(
                            eval_id,
                            ClientEvalReply::Indeterminate {
                                reason: why.to_owned(),
                            },
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    fn capture_eval_snapshot(
        &mut self,
        eval_id: String,
        value: serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.view.update(cx, |view, cx| view.begin_capture(cx));
        let Some(rx) = self.view.read(cx).snapshot_png(cx) else {
            self.view.update(cx, |view, cx| view.end_capture(cx));
            self._eval_timeout_task = None;
            self._eval_snapshot_task = None;
            if self
                .active_eval
                .as_ref()
                .is_some_and(|a| a.eval_id == eval_id)
            {
                self.active_eval = None;
            }
            self.send_eval_reply(
                eval_id,
                ClientEvalReply::Error {
                    message: "artifact webview is not mounted for screenshot".to_owned(),
                },
                cx,
            );
            cx.notify();
            return;
        };
        self._eval_snapshot_task = Some(cx.spawn_in(window, async move |this, cx| {
            let captured = rx.await;
            let encoded = match captured {
                Ok(Ok(raw)) => {
                    cx.background_executor()
                        .spawn(async move {
                            meh_app_web::web::cap_png_bytes(raw).map(|png| STANDARD.encode(png))
                        })
                        .await
                }
                Ok(Err(message)) => Err(message),
                Err(_) => Err("screenshot capture was cancelled".to_owned()),
            };
            let _ = this.update(cx, |this, cx| {
                this.view.update(cx, |view, cx| view.end_capture(cx));
                if !this
                    .active_eval
                    .as_ref()
                    .is_some_and(|a| a.eval_id == eval_id)
                {
                    return;
                }
                this._eval_timeout_task = None;
                this._eval_snapshot_task = None;
                this.active_eval = None;
                let reply = match encoded {
                    Ok(b64) => ClientEvalReply::Ok {
                        value,
                        screenshot_png_base64: Some(b64),
                    },
                    Err(message) => ClientEvalReply::Error { message },
                };
                this.send_eval_reply(eval_id, reply, cx);
                cx.notify();
            });
        }));
    }

    fn stop_inspection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.eval_allowed = false;
        let artifact = self.artifact;
        self.hub.update(cx, |hub, _| {
            hub.board.artifacts_mut().set_eval_paused(artifact, true);
        });
        self._eval_timeout_task = None;
        self._eval_snapshot_task = None;
        let running = self.active_eval.take();
        self.push_inspect_state(cx);
        if let Some(active) = running {
            self.view.update(cx, |view, cx| {
                view.end_capture(cx);
                view.cancel_eval(cx);
            });
            self.send_eval_reply(active.eval_id, ClientEvalReply::StoppedByUser, cx);
            if active.ran_script {
                self.view.update(cx, |view, cx| view.recreate_web(cx));
                self.sync_host_from_store(window, cx);
                self.push_inspect_state(cx);
            }
        }
        cx.notify();
    }

    fn resume_inspection(&mut self, cx: &mut Context<Self>) {
        self.eval_allowed = true;
        let artifact = self.artifact;
        self.hub.update(cx, |hub, _| {
            hub.board.artifacts_mut().set_eval_paused(artifact, false);
        });
        self.push_inspect_state(cx);
        cx.notify();
    }

    fn fetch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            self.error = Some("Not connected to gateway".to_owned());
            cx.notify();
            return;
        };
        let gateway = link.paired().gateway;
        let known_hashes = self
            .hub
            .read(cx)
            .board
            .artifacts()
            .known_hashes_for(gateway, self.artifact);
        let artifact = self.artifact;
        self.fetch_seq = self.fetch_seq.wrapping_add(1);
        let req_seq = self.fetch_seq;
        self.loading = true;
        self.error = None;
        cx.notify();
        self._fetch_task = Some(cx.spawn_in(window, async move |this, cx| {
            let reply = link
                .tell(ReadArtifact {
                    artifact,
                    version: None,
                    known_state_rev: None,
                    known_hashes,
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.fetch_seq != req_seq {
                    return;
                }
                this.loading = false;
                if this.deleted {
                    return;
                }
                match reply {
                    Ok(reply) => {
                        this.deleted = false;
                        this.error = None;
                        let version_changed = this
                            .loaded_version
                            .is_some_and(|prev| prev != reply.summary.latest_version);
                        if version_changed {
                            this.clear_active_eval_for_reload(
                                "artifact updated to a new version",
                                cx,
                            );
                        }
                        this.loaded_version = Some(reply.summary.latest_version);
                        this.last_pushed_sandboxed = Some(reply.summary.is_sandboxed);
                        this.hub.update(cx, |hub, _| {
                            hub.board
                                .artifacts_mut()
                                .apply_read_reply(gateway, artifact, reply);
                        });
                        if this.is_shown {
                            this.sync_host_from_store(window, cx);
                            this.drain_mutations(cx);
                        }
                    }
                    Err(err) => {
                        if matches!(
                            err,
                            meh_link::client::ClientError::Refused {
                                code: meh_link::api::ErrorCode::Gone,
                                ..
                            }
                        ) {
                            this.deleted = true;
                        } else {
                            this.error = Some(err.to_string());
                        }
                    }
                }
                cx.notify();
            });
        }));
    }

    fn start_follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            return;
        };
        if let Some((prev_gw, prev_id)) = self.subscription.take() {
            self.hub.update(cx, |hub, _| {
                hub.board
                    .artifacts_mut()
                    .unsubscribe(prev_gw, self.artifact, prev_id);
            });
        }
        let gateway = link.paired().gateway;
        let artifact = self.artifact;
        let sub_id = self.hub.update(cx, |hub, _| {
            hub.board.artifacts_mut().subscribe(gateway, artifact)
        });
        self.subscription = Some((gateway, sub_id));
        let mut following = link.follow_artifact(artifact);
        self._follow_task = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = following.news.recv().await {
                let keep_going = this.update_in(cx, |this, window, cx| {
                    let is_deleted = matches!(event, ArtifactEvent::Deleted);
                    let result = this.hub.update(cx, |hub, cx| {
                        let res = hub
                            .board
                            .artifacts_mut()
                            .apply_event(gateway, artifact, sub_id, event);
                        if matches!(res, ApplyEventResult::Applied(_)) {
                            cx.notify();
                        }
                        res
                    });
                    match result {
                        ApplyEventResult::StaleSubscription => false,
                        ApplyEventResult::Ignored => true,
                        ApplyEventResult::Applied(delta) => {
                            if delta.deleted || is_deleted {
                                this.deleted = true;
                                this.loading = false;
                                this.fetch_seq = this.fetch_seq.wrapping_add(1);
                                this._fetch_task = None;
                                this._drain_task = None;
                                this._drain_retry_task = None;
                                this.draining = false;
                                this.clear_active_eval_for_reload("artifact deleted", cx);
                                this.view.update(cx, |view, cx| view.unload(cx));
                                cx.notify();
                                return false;
                            }
                            if delta.reload_content {
                                this.fetch(window, cx);
                            } else if delta.state_changed {
                                this.push_state_to_host(cx);
                            }
                            cx.notify();
                            true
                        }
                    }
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn sync_host_from_store(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_shown {
            return;
        }
        let Some(gateway) = self.gateway_id(cx) else {
            return;
        };
        let Some((input, state_gen)) = self.hub.update(cx, |hub, _| {
            let store = hub.board.artifacts_mut();
            let files = store.bundle_files(gateway, self.artifact)?;
            let entry = store.entry(gateway, self.artifact)?;
            let summary = entry.summary.clone()?;
            let state_gen = entry.state_generation;
            Some((
                ArtifactViewInput {
                    gateway,
                    summary,
                    files,
                    state: entry.optimistic_state(),
                    state_rev: entry.confirmed_rev,
                    state_schema_version: entry.confirmed_schema_version,
                    pending: entry.pending.len(),
                    has_conflict: entry.conflict().is_some(),
                },
                state_gen,
            ))
        }) else {
            return;
        };
        let palette = self.palette(cx);
        self.last_palette = Some(palette);
        self.last_pushed_state_gen = Some(state_gen);
        self.last_pushed_sandboxed = Some(input.summary.is_sandboxed);
        self.view
            .update(cx, |view, cx| view.show(input, &palette, window, cx));
    }

    fn push_state_to_host(&mut self, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway_id(cx) else {
            return;
        };
        let snapshot = {
            let hub = self.hub.read(cx);
            let Some(entry) = hub.board.artifacts().entry(gateway, self.artifact) else {
                return;
            };
            if self.last_pushed_state_gen == Some(entry.state_generation) {
                return;
            }
            (
                entry.state_generation,
                entry.optimistic_state(),
                entry.confirmed_rev,
                entry.confirmed_schema_version,
                entry.pending.len(),
                entry.conflict().is_some(),
            )
        };
        self.last_pushed_state_gen = Some(snapshot.0);
        self.view.update(cx, |view, cx| {
            view.with_host(cx, |host| {
                host.update_state(snapshot.1, snapshot.2, snapshot.3, snapshot.4, snapshot.5);
            });
        });
    }

    fn push_subscribed_topics(&mut self, force: bool, cx: &mut Context<Self>) {
        let index_gen = self.hub.read(cx).index.generation();
        if !force && self.last_pushed_topics_gen == Some(index_gen) {
            return;
        }
        let topics = self
            .view
            .update(cx, |view, cx| view.with_host(cx, |h| h.subscribed_topics()))
            .unwrap_or_default();
        self.last_pushed_topics_gen = Some(index_gen);
        if topics.is_empty() {
            return;
        }
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let results: Vec<(
            meh_proto::ui::artifact::ArtifactQueryTopic,
            meh_proto::ui::artifact::ArtifactTopicData,
        )> = {
            let hub = self.hub.read(cx);
            let Some(summary) = hub.index.artifacts.get(&self.artifact).cloned() else {
                return;
            };
            let ctx = context_from_index(&hub.index, summary, self.thread);
            topics
                .into_iter()
                .map(|topic| (topic, query_topic_default(&hub.index, &ctx, topic, now_ms)))
                .collect()
        };
        self.view.update(cx, |view, cx| {
            view.with_host(cx, |host| {
                for (topic, data) in results {
                    host.push_topic(topic, data);
                }
            });
        });
    }

    fn drain_mutations(&mut self, cx: &mut Context<Self>) {
        if self.draining {
            return;
        }
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            return;
        };
        let gateway = link.paired().gateway;
        let artifact = self.artifact;
        let owner = self.subscription.map(|(_, id)| id);
        let next = self.hub.update(cx, |hub, _| {
            hub.board
                .artifacts_mut()
                .next_mutation_to_send(gateway, artifact, owner)
        });
        let Some(mutation) = next else {
            return;
        };
        self.draining = true;
        self._drain_task = Some(cx.spawn(async move |this, cx| {
            let mut current = Some(mutation);
            while let Some(mutation) = current {
                let op_id = mutation.operation_id.clone();
                let res = link.tell(MutateArtifactState { artifact, mutation }).await;
                let step = this.update(cx, |this, cx| {
                    match res {
                        Ok(outcome) => {
                            this.drain_retries = 0;
                            this._drain_retry_task = None;
                            let is_conflict =
                                matches!(outcome, StateMutationOutcome::Conflict { .. });
                            this.hub.update(cx, |hub, _| {
                                hub.board
                                    .artifacts_mut()
                                    .finish_mutation_outcome(gateway, artifact, &op_id, outcome);
                            });
                            this.push_state_to_host(cx);
                            cx.notify();
                            if is_conflict {
                                this.draining = false;
                                return None;
                            }
                        }
                        Err(err) => {
                            let is_transport = err.is_no_answer();
                            this.hub.update(cx, |hub, _| {
                                if is_transport {
                                    hub.board
                                        .artifacts_mut()
                                        .finish_mutation_transport_error(gateway, artifact, &op_id);
                                } else {
                                    hub.board.artifacts_mut().finish_mutation_rejected(
                                        gateway,
                                        artifact,
                                        &op_id,
                                        err.to_string(),
                                    );
                                }
                            });
                            this.push_state_to_host(cx);
                            this.draining = false;
                            if is_transport && this.is_shown {
                                let delay_secs = match this.drain_retries {
                                    0 => 2,
                                    1 => 5,
                                    _ => 15,
                                };
                                this.drain_retries = this.drain_retries.saturating_add(1);
                                this._drain_retry_task = Some(cx.spawn(async move |this, cx| {
                                    cx.background_executor()
                                        .timer(Duration::from_secs(delay_secs))
                                        .await;
                                    let _ = this.update(cx, |this, cx| {
                                        this._drain_retry_task = None;
                                        if this.is_shown && !this.deleted {
                                            this.drain_mutations(cx);
                                        }
                                    });
                                }));
                            }
                            cx.notify();
                            return None;
                        }
                    }
                    let owner = this.subscription.map(|(_, id)| id);
                    let next = this.hub.update(cx, |hub, _| {
                        hub.board
                            .artifacts_mut()
                            .next_mutation_to_send(gateway, artifact, owner)
                    });
                    if next.is_none() {
                        this.draining = false;
                    }
                    next
                });
                match step {
                    Ok(next) => current = next,
                    Err(_) => break,
                }
            }
        }));
    }

    fn resolve_use_latest(&mut self, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway_id(cx) else {
            return;
        };
        self.hub.update(cx, |hub, _| {
            hub.board
                .artifacts_mut()
                .resolve_use_latest(gateway, self.artifact);
        });
        self.push_state_to_host(cx);
        cx.notify();
    }

    fn resolve_retry_mine(&mut self, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway_id(cx) else {
            return;
        };
        let res = self.hub.update(cx, |hub, _| {
            hub.board
                .artifacts_mut()
                .resolve_retry_mine(gateway, self.artifact)
        });
        if let Err(why) = res {
            cx.emit(CardEvent::Cant(why));
            return;
        }
        self.push_state_to_host(cx);
        self.drain_mutations(cx);
        cx.notify();
    }

    fn run_manage(
        &mut self,
        action: ManageArtifactAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            return;
        };
        let artifact = self.artifact;
        let reload_after = matches!(
            action,
            ManageArtifactAction::RestoreVersion { .. }
                | ManageArtifactAction::RestoreCheckpoint { .. }
                | ManageArtifactAction::RestoreArchived
        );
        cx.spawn_in(window, async move |this, cx| {
            let res = link.tell(ManageArtifact { artifact, action }).await;
            let _ = this.update_in(cx, |this, window, cx| match res {
                Ok(_) => {
                    if reload_after {
                        this.fetch(window, cx);
                    }
                    cx.notify();
                }
                Err(err) => {
                    cx.emit(CardEvent::Cant(err.to_string()));
                }
            });
        })
        .detach();
    }

    fn reply_ok(frame: &WeakEntity<ArtifactFrame>, req: ArtifactRequestRef, cx: &mut App) {
        let _ = frame.update(cx, |frame, _| frame.resolve(req, None));
    }

    fn reply_err(
        frame: &WeakEntity<ArtifactFrame>,
        req: ArtifactRequestRef,
        why: &str,
        cx: &mut App,
    ) {
        let _ = frame.update(cx, |frame, _| frame.reject(req, why));
    }

    fn handle_action(
        &mut self,
        frame: WeakEntity<ArtifactFrame>,
        action: ArtifactAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            ArtifactAction::Loaded => {
                if self.active_eval.is_some() && self.view.read(cx).active_eval_id(cx).is_none() {
                    self.clear_active_eval_for_reload("artifact updated while inspecting", cx);
                }
                self.push_inspect_state(cx);
                cx.notify();
            }
            ArtifactAction::EvalFinished { eval_id, reply } => {
                let wants_screenshot = self
                    .active_eval
                    .as_ref()
                    .is_some_and(|active| active.eval_id == eval_id && active.wants_screenshot);
                if wants_screenshot && let ClientEvalReply::Ok { value, .. } = reply {
                    self.capture_eval_snapshot(eval_id, value, window, cx);
                    return;
                }
                self._eval_timeout_task = None;
                self._eval_snapshot_task = None;
                if self
                    .active_eval
                    .as_ref()
                    .is_some_and(|active| active.eval_id == eval_id)
                {
                    self.active_eval = None;
                }
                self.send_eval_reply(eval_id, reply, cx);
                cx.notify();
            }
            ArtifactAction::StateMutate {
                request: req,
                artifact,
                ops,
            } => {
                if artifact != self.artifact {
                    Self::reply_err(&frame, req, "Artifact mismatch", cx);
                    return;
                }
                let Some(gateway) = self.gateway_id(cx) else {
                    Self::reply_err(&frame, req, "Not connected to gateway", cx);
                    return;
                };
                let res = self.hub.update(cx, |hub, _| {
                    hub.board
                        .artifacts_mut()
                        .enqueue_mutation(gateway, self.artifact, ops)
                });
                match res {
                    Ok(()) => {
                        let snapshot = {
                            let hub = self.hub.read(cx);
                            hub.board
                                .artifacts()
                                .entry(gateway, self.artifact)
                                .map(|entry| {
                                    serde_json::json!({
                                        "state": entry.optimistic_state(),
                                        "rev": entry.confirmed_rev,
                                        "schemaVersion": entry.confirmed_schema_version,
                                        "pending": entry.pending.len(),
                                        "hasConflict": entry.conflict().is_some(),
                                    })
                                })
                        };
                        let _ = frame.update(cx, |frame, _| frame.resolve(req, snapshot));
                        self.drain_mutations(cx);
                        cx.notify();
                    }
                    Err(why) => {
                        Self::reply_err(&frame, req, &why, cx);
                    }
                }
            }
            ArtifactAction::PrefillComposer {
                request: req,
                artifact,
                name,
                text,
            } => {
                cx.emit(CardEvent::PrefillArtifactMessage {
                    thread: self.thread,
                    origin: ArtifactMessageOrigin { artifact, name },
                    text,
                });
                Self::reply_ok(&frame, req, cx);
            }
            ArtifactAction::Query {
                request: req,
                query,
            } => {
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                let result = {
                    let hub = self.hub.read(cx);
                    hub.index
                        .artifacts
                        .get(&self.artifact)
                        .cloned()
                        .map(|summary| {
                            let ctx = context_from_index(&hub.index, summary, self.thread);
                            run_query(&hub.index, &ctx, &query, now_ms)
                        })
                };
                match result {
                    Some(data) => {
                        let _ = frame.update(cx, |frame, _| frame.resolve_topic(req, data));
                    }
                    None => Self::reply_err(&frame, req, "Artifact metadata is not loaded", cx),
                }
            }
            ArtifactAction::Subscribed { .. } => {
                self.push_subscribed_topics(true, cx);
            }
            ArtifactAction::OpenThread {
                request: req,
                thread,
            } => {
                if self.hub.read(cx).index.threads.contains_key(&thread) {
                    cx.emit(CardEvent::OpenThread(thread));
                    Self::reply_ok(&frame, req, cx);
                } else {
                    Self::reply_err(&frame, req, "Thread not found", cx);
                }
            }
            ArtifactAction::OpenArtifact {
                request: req,
                artifact,
            } => {
                if self.hub.read(cx).index.artifacts.contains_key(&artifact) {
                    cx.emit(CardEvent::OpenArtifact(artifact));
                    Self::reply_ok(&frame, req, cx);
                } else {
                    Self::reply_err(&frame, req, "Artifact not found", cx);
                }
            }
            ArtifactAction::OpenFile {
                request: req,
                path,
                line,
            } => {
                let target_thread = self.thread.or_else(|| {
                    let hub = self.hub.read(cx);
                    let summary = hub.index.artifacts.get(&self.artifact)?;
                    let candidate = match summary.scope {
                        ArtifactScope::Thread(t) => Some(t),
                        ArtifactScope::Space(s) => hub.index.spaces.get(&s).map(|sp| sp.thread_id),
                        ArtifactScope::Project(_) | ArtifactScope::Global => None,
                    }?;
                    hub.index
                        .threads
                        .contains_key(&candidate)
                        .then_some(candidate)
                });
                let Some(target_thread) = target_thread else {
                    Self::reply_err(&frame, req, "No thread context to open file", cx);
                    return;
                };
                let target_path = match line {
                    Some(n) => format!("{path}:{n}"),
                    None => path,
                };
                cx.emit(CardEvent::OpenFileIn {
                    thread: target_thread,
                    path: target_path,
                });
                Self::reply_ok(&frame, req, cx);
            }
            ArtifactAction::OpenLink { request: req, url } => {
                let (tx, rx) = tokio::sync::oneshot::channel();
                cx.emit(CardEvent::Confirm {
                    question: format!("Open this link?\n\n{url}"),
                    button: "Open link".to_owned(),
                    reply: std::cell::RefCell::new(Some(tx)),
                });
                cx.spawn(async move |this, cx| {
                    let confirmed = rx.await.is_ok();
                    let _ = this.update(cx, |this, cx| {
                        if confirmed && this.view.read(cx).is_request_current(req, cx) {
                            cx.emit(CardEvent::OpenLink(url));
                            Self::reply_ok(&frame, req, cx);
                        } else {
                            Self::reply_err(&frame, req, "Cancelled", cx);
                        }
                    });
                })
                .detach();
            }
            ArtifactAction::Toast {
                request: req,
                message,
            } => {
                cx.emit(CardEvent::Done(message));
                Self::reply_ok(&frame, req, cx);
            }
            ArtifactAction::Copy { request: req, text } => {
                cx.emit(CardEvent::Copy(text));
                cx.emit(CardEvent::Done("Copied".to_owned()));
                Self::reply_ok(&frame, req, cx);
            }
            ArtifactAction::Download {
                request: req,
                name,
                bytes,
                ..
            } => {
                let home = std::env::home_dir().unwrap_or_default();
                let downloads = home.join("Downloads");
                let starts_in = if downloads.is_dir() { downloads } else { home };
                let asked = cx.prompt_for_new_path(&starts_in, Some(&name));
                cx.spawn_in(window, async move |this, cx| {
                    let chosen = match asked.await {
                        Ok(Ok(path)) => path,
                        _ => None,
                    };
                    let Some(path) = chosen else {
                        let _ = cx.update(|_, cx| Self::reply_err(&frame, req, "Cancelled", cx));
                        return;
                    };
                    let written = cx
                        .background_executor()
                        .spawn(async move { std::fs::write(&path, &bytes) })
                        .await;
                    let _ = this.update(cx, |_, cx| match written {
                        Ok(()) => {
                            Self::reply_ok(&frame, req, cx);
                            cx.emit(CardEvent::Done(format!("Saved {name}")));
                        }
                        Err(err) => {
                            let why = format!("Couldn't save {name}: {err}");
                            Self::reply_err(&frame, req, &why, cx);
                            cx.emit(CardEvent::Cant(why));
                        }
                    });
                })
                .detach();
            }
            ArtifactAction::ReportDiagnostic {
                artifact,
                version,
                message,
                source,
                line,
            } => {
                let Some(link) = self.hub.read(cx).board.link.clone() else {
                    return;
                };
                cx.spawn(async move |_, _| {
                    let _ = link
                        .tell(ReportArtifactDiagnostic {
                            artifact,
                            version,
                            message,
                            source,
                            line,
                        })
                        .await;
                })
                .detach();
            }
            ArtifactAction::KeyDown {
                key,
                shift,
                ctrl,
                alt,
                meta,
            } => {
                cx.emit(CardEvent::KeyFromPage {
                    panel: format!("artifact:{}", self.artifact),
                    key,
                    modifiers: Modifiers {
                        shift,
                        control: ctrl,
                        alt,
                        platform: meta,
                        function: false,
                    },
                });
            }
            ArtifactAction::KeyUp(key) => {
                cx.emit(CardEvent::KeyUpInPage(key));
            }
            ArtifactAction::CoverPressed => {
                cx.emit(CardEvent::CoverPressed);
            }
            ArtifactAction::PointerDown => {
                cx.emit(CardEvent::PageUsed);
            }
        }
    }

    fn menu_button(&self, ctx: &RenderCardCtx<'_>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let summary = self.summary(cx)?;
        let spots = ctx.spots.clone();
        let entity = cx.entity();
        let colours = look(cx).its.colours;
        let button = div()
            .id("artifact-header-menu")
            .named("Artifact actions")
            .relative()
            .h(px(26.))
            .w(px(26.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(colours.raise_2.0)))
            .child(
                ui::icon("ellipsis")
                    .size(px(15.))
                    .text_color(rgb(colours.quiet.0)),
            )
            .child(spots.record(MENU_SPOT.into()))
            .on_click(cx.listener(move |this, _, _window, cx| {
                let at = spots.menu_from_the_left(MENU_SPOT);
                let mut lines = Vec::new();
                if summary.latest_version > 1 {
                    let prev = summary.latest_version - 1;
                    let expected = Some(summary.latest_version);
                    let entity = entity.clone();
                    lines.push(CardMenuLine {
                        label: format!("Restore version {prev}"),
                        icon: Some("rotate-ccw-clock"),
                        on: false,
                        run: Rc::new(move |window, cx| {
                            entity.update(cx, |this, cx| {
                                this.run_manage(
                                    ManageArtifactAction::RestoreVersion {
                                        version: prev,
                                        expected_version: expected,
                                    },
                                    window,
                                    cx,
                                );
                            });
                        }),
                    });
                }
                if let ArtifactScope::Thread(scope_thread) = summary.scope {
                    let target =
                        this.hub
                            .read(cx)
                            .index
                            .threads
                            .get(&scope_thread)
                            .and_then(|listed| {
                                listed
                                    .target
                                    .space()
                                    .map(|id| (ArtifactScope::Space(id), "Keep in space"))
                                    .or_else(|| {
                                        listed.target.project().map(|id| {
                                            (ArtifactScope::Project(id), "Keep in project")
                                        })
                                    })
                            });
                    if let Some((target, label)) = target {
                        let entity = entity.clone();
                        lines.push(CardMenuLine {
                            label: label.to_owned(),
                            icon: Some("bookmark"),
                            on: false,
                            run: Rc::new(move |window, cx| {
                                entity.update(cx, |this, cx| {
                                    this.run_manage(
                                        ManageArtifactAction::Promote { target },
                                        window,
                                        cx,
                                    );
                                });
                            }),
                        });
                    }
                }
                {
                    let entity = entity.clone();
                    let is_pinned = this
                        .hub
                        .read(cx)
                        .index
                        .state
                        .artifacts_pinned
                        .get(&this.artifact)
                        == Some(&true);
                    let artifact = this.artifact;
                    lines.push(CardMenuLine {
                        label: if is_pinned {
                            "Unpin from sidebar".to_owned()
                        } else {
                            "Pin to sidebar".to_owned()
                        },
                        icon: Some(if is_pinned { "pin-off" } else { "pin" }),
                        on: is_pinned,
                        run: Rc::new(move |_, cx| {
                            entity.update(cx, |_, cx| {
                                cx.emit(CardEvent::PinArtifact {
                                    artifact,
                                    pinned: !is_pinned,
                                });
                            });
                        }),
                    });
                }
                {
                    let entity = entity.clone();
                    lines.push(CardMenuLine {
                        label: "Reload".to_owned(),
                        icon: Some("refresh-cw"),
                        on: false,
                        run: Rc::new(move |window, cx| {
                            entity.update(cx, |this, cx| {
                                this.clear_active_eval_for_reload("artifact reloaded by user", cx);
                                this.view.update(cx, |v, cx| v.reload(cx));
                                this.fetch(window, cx);
                            });
                        }),
                    });
                }
                {
                    let entity = entity.clone();
                    let eval_allowed = this.eval_allowed;
                    lines.push(CardMenuLine {
                        label: if eval_allowed {
                            "Pause inspection".to_owned()
                        } else {
                            "Resume inspection".to_owned()
                        },
                        icon: Some(if eval_allowed { "eye-off" } else { "eye" }),
                        on: !eval_allowed,
                        run: Rc::new(move |window, cx| {
                            entity.update(cx, |this, cx| {
                                if eval_allowed {
                                    this.stop_inspection(window, cx);
                                } else {
                                    this.resume_inspection(cx);
                                }
                            });
                        }),
                    });
                }
                {
                    let entity = entity.clone();
                    let is_archived = summary.archived_at_ms.is_some();
                    lines.push(CardMenuLine {
                        label: if is_archived {
                            "Restore artifact".to_owned()
                        } else {
                            "Archive".to_owned()
                        },
                        icon: Some(if is_archived { "undo-2" } else { "archive" }),
                        on: false,
                        run: Rc::new(move |window, cx| {
                            entity.update(cx, |this, cx| {
                                let action = if is_archived {
                                    ManageArtifactAction::RestoreArchived
                                } else {
                                    ManageArtifactAction::Archive
                                };
                                this.run_manage(action, window, cx);
                            });
                        }),
                    });
                }
                cx.emit(CardEvent::ShowMenu {
                    title: "",
                    at,
                    lines,
                });
            }))
            .into_any_element();
        Some(button)
    }

    fn render_inspect_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look_now = look(cx);
        let colours = look_now.its.colours;
        if let Some(active) = &self.active_eval {
            let label = match active.agent_name.as_deref().filter(|s| !s.is_empty()) {
                Some(name) => format!("{name} inspecting"),
                None => "Agent inspecting".to_owned(),
            };
            return Some(
                div()
                    .w_full()
                    .px(px(14.))
                    .py(px(6.))
                    .bg(rgb(colours.raise.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().size(px(6.)).rounded(px(999.)).bg(rgb(colours.ring.0)))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(colours.text.0))
                                    .child(label),
                            ),
                    )
                    .child(
                        div()
                            .id("artifact-stop-inspection")
                            .named("Stop inspection")
                            .px(px(10.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .bg(button_ground(&look_now))
                            .hover(move |s| s.bg(button_pointed_at(&look_now)))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(colours.text.0))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.stop_inspection(window, cx);
                            }))
                            .child("Stop"),
                    )
                    .into_any_element(),
            );
        }
        if !self.eval_allowed {
            return Some(
                div()
                    .w_full()
                    .px(px(14.))
                    .py(px(6.))
                    .bg(rgb(colours.raise.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(colours.quiet.0))
                            .child("Inspection paused"),
                    )
                    .child(
                        div()
                            .id("artifact-resume-inspection")
                            .named("Resume inspection")
                            .px(px(10.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .bg(button_ground(&look_now))
                            .hover(move |s| s.bg(button_pointed_at(&look_now)))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(colours.text.0))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.resume_inspection(cx);
                            }))
                            .child("Resume"),
                    )
                    .into_any_element(),
            );
        }
        None
    }

    fn render_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look = look(cx);
        let colours = look.its.colours;
        let summary = self.summary(cx);
        if summary.as_ref().is_some_and(|s| s.archived_at_ms.is_some()) {
            return Some(
                div()
                    .w_full()
                    .px(px(14.))
                    .py(px(8.))
                    .bg(rgb(colours.raise.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(colours.quiet.0))
                            .child("Archived artifact"),
                    )
                    .child(
                        div()
                            .id("artifact-restore-archived")
                            .named("Restore artifact")
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .bg(button_ground(&look))
                            .hover(move |s| s.bg(button_pointed_at(&look)))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(colours.text.0))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.run_manage(ManageArtifactAction::RestoreArchived, window, cx);
                            }))
                            .child("Restore"),
                    )
                    .into_any_element(),
            );
        }
        let gateway = self.gateway_id(cx)?;
        let conflict = self
            .hub
            .read(cx)
            .board
            .artifacts()
            .entry(gateway, self.artifact)
            .and_then(|e| e.conflict())?;
        let label = if conflict.schema_mismatch {
            "Updated to a newer structure"
        } else {
            "Updated elsewhere"
        };
        Some(
            div()
                .w_full()
                .px(px(14.))
                .py(px(8.))
                .bg(rgb(colours.raise.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(colours.text.0))
                        .child(label),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("artifact-conflict-use-latest")
                                .named("Use latest")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(button_ground(&look))
                                .hover(move |s| s.bg(button_pointed_at(&look)))
                                .cursor_pointer()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(colours.text.0))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.resolve_use_latest(cx);
                                }))
                                .child("Use latest"),
                        )
                        .when(!conflict.schema_mismatch, |row| {
                            row.child(
                                div()
                                    .id("artifact-conflict-retry-mine")
                                    .named("Retry mine")
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .bg(button_ground(&look))
                                    .hover(move |s| s.bg(button_pointed_at(&look)))
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(colours.text.0))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.resolve_retry_mine(cx);
                                    }))
                                    .child("Retry mine"),
                            )
                        }),
                )
                .into_any_element(),
        )
    }

    fn render_body(&mut self, ctx: &RenderCardCtx<'_>, cx: &mut Context<Self>) -> AnyElement {
        if self.is_shown {
            self.sync_theme(cx);
        }
        let look = look(cx);
        let colours = look.its.colours;
        if self.deleted {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.))
                .child(ui::quiet("This artifact was deleted", cx))
                .into_any_element();
        }
        if let Some(problem) = self
            .error
            .clone()
            .or_else(|| self.view.read(cx).problem(cx))
        {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .p(px(24.))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(colours.quiet.0))
                        .child(problem),
                )
                .child(
                    div()
                        .id("artifact-retry-load")
                        .named("Retry")
                        .px(px(12.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .bg(button_ground(&look))
                        .hover(move |s| s.bg(button_pointed_at(&look)))
                        .cursor_pointer()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(colours.text.0))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.error = None;
                            this.view.update(cx, |v, cx| v.reload(cx));
                            this.fetch(window, cx);
                        }))
                        .child("Retry"),
                )
                .into_any_element();
        }
        let inspect_banner = self.render_inspect_banner(cx);
        let banner = self.render_banner(cx);
        let tab_menu = if self.in_tab && self.thread.is_some() {
            self.menu_button(ctx, cx).map(|btn| {
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(4.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(btn)
                    .into_any_element()
            })
        } else {
            None
        };
        let web = self.view.read(cx).render();
        let loading = self.loading && !self.view.read(cx).is_visible(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(tab_menu)
            .children(inspect_banner)
            .children(banner)
            .child(
                div()
                    .flex_1()
                    .size_full()
                    .relative()
                    .child(web)
                    .when(loading, |el| {
                        el.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(ui::quiet("Loading artifact...", cx)),
                        )
                    }),
            )
            .into_any_element()
    }
}

pub(crate) struct ArtifactCard {
    entity: Entity<ArtifactCardView>,
    _watching: [Subscription; 2],
}

impl ArtifactCard {
    pub(crate) fn open(
        thread: ThreadId,
        artifact: ArtifactId,
        args: OpenCardArgs<'_>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let entity = cx.new(|cx| ArtifactCardView::new(Some(thread), artifact, args, window, cx));
        let watching = watch(&entity, window, cx);
        Self {
            entity,
            _watching: watching,
        }
    }

    pub(crate) fn open_standalone(
        artifact: ArtifactId,
        args: OpenCardArgs<'_>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let entity = cx.new(|cx| ArtifactCardView::new(None, artifact, args, window, cx));
        let watching = watch(&entity, window, cx);
        Self {
            entity,
            _watching: watching,
        }
    }
}

impl OpenCard for ArtifactCard {
    fn shown(&mut self, window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |view, cx| view.shown(window, cx));
    }

    fn hidden(&mut self, _window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |view, cx| view.hidden(cx));
    }

    fn set_in_tab(&mut self, in_tab: bool, cx: &mut App) {
        self.entity.update(cx, |view, cx| {
            view.in_tab = in_tab;
            view.view.update(cx, |v, cx| v.set_on_panel(!in_tab, cx));
            view.sync_theme(cx);
        });
    }

    fn set_covered(&mut self, is_covered: bool, cx: &mut App) {
        self.entity.update(cx, |view, cx| {
            view.view.update(cx, |v, cx| v.set_covered(is_covered, cx));
        });
    }

    fn render(
        &mut self,
        ctx: &RenderCardCtx<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.entity.update(cx, |view, cx| view.render_body(ctx, cx))
    }

    fn header_action(&self, ctx: &RenderCardCtx<'_>, cx: &mut App) -> Option<AnyElement> {
        self.entity.update(cx, |view, cx| view.menu_button(ctx, cx))
    }

    fn surface(&self, cx: &App) -> Option<WebSurface> {
        let view = self.entity.read(cx);
        let art = view.view.read(cx);
        let (web, bounds) = art.webs(cx)?;
        let names = art.names(cx).map(|(names, _, label)| (names, label));
        Some(WebSurface { web, bounds, names })
    }

    fn reconnected(&mut self, window: &mut Window, cx: &mut App) {
        self.entity
            .update(cx, |view, cx| view.reconnected(window, cx));
    }

    fn ambient_reply(&self, cx: &App) -> Option<meh_proto::event::ReplyTo> {
        let view = self.entity.read(cx);
        if view.deleted {
            return None;
        }
        let name = view
            .summary(cx)
            .map(|s| s.name)
            .unwrap_or_else(|| "Artifact".to_owned());
        Some(meh_proto::event::ReplyTo::open_artifact(
            view.artifact,
            name,
        ))
    }
}

#[cfg(test)]
mod tests {
    use crate::ui;

    #[test]
    fn artifact_ui_icons_all_exist_in_bundle() {
        for name in [
            "ellipsis",
            "rotate-ccw-clock",
            "bookmark",
            "pin",
            "pin-off",
            "refresh-cw",
            "eye",
            "eye-off",
            "archive",
            "undo-2",
            "layout-grid",
        ] {
            assert!(ui::has_icon(name), "missing bundled icon '{name}'");
        }
    }
}

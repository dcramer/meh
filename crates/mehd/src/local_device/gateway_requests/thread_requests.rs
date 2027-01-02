use crate::{
    local_device::{LocalDevice, NO_GATEWAY},
    panels::{self, preview},
    runner::ScreenStream,
    worker::Said,
};
use meh_link::{
    api::{
        PutAway, Report, ThreadCommand,
        screen::FollowScreen,
        thread_rpc::{self, ThreadRequest},
    },
    rpc::{RpcError, RpcResult, answer, fine},
};
use meh_proto::{
    event::Archived,
    extension::may_note,
    id::{DeviceId, ThreadId},
};
use meh_thread::ClientCursor;

impl LocalDevice {
    pub(super) async fn handle_thread_request(
        &self,
        thread: ThreadId,
        what: ThreadRequest,
        device: Option<DeviceId>,
    ) -> RpcResult {
        match what {
            ThreadRequest::ThreadCommand(command) => {
                answer(command, |command| {
                    self.handle_thread_command(thread, command, device)
                })
                .await
            }
            ThreadRequest::Panels(panels) => {
                answer(panels, async |_| fine(panels::tabs(self, thread).await)).await
            }
            ThreadRequest::Panel(panel) => {
                answer(panel, async |thread_rpc::Panel { panel, action, at }| {
                    panels::act(self, (thread, device), &panel, action, at).await
                })
                .await
            }
            ThreadRequest::App(app) => {
                answer(app, async |app| {
                    let block_ref = (app.seq, app.index);
                    let mcp_proxy = &self.0.mcp_proxy;
                    mcp_proxy
                        .handle_app_request(
                            self,
                            thread,
                            block_ref,
                            &app.method,
                            app.params,
                            device,
                        )
                        .await
                })
                .await
            }
            ThreadRequest::Resource(its) => {
                answer(its, async |its| {
                    self.0
                        .mcp_proxy
                        .open_resource(self, thread, (its.seq, its.index))
                        .await
                })
                .await
            }
            ThreadRequest::Fetch(fetch) => {
                answer(fetch, async |its| {
                    self.check_sandbox_url(
                        thread,
                        &format!("http://localhost:{}/", its.fetch.port),
                    )
                    .await?;
                    let host = self.0.runtime.preview_host(thread);
                    let host = host.ok_or("its dev server isn't running")?;
                    let fetched = preview::fetch(host, its.fetch).await?;
                    fine(match self.0.worker.is_sandboxed(thread) {
                        Ok(false) => fetched,
                        _ => preview::only_leading_out(fetched),
                    })
                })
                .await
            }
            ThreadRequest::LookInFolder(look) => {
                answer(look, |its| self.look_in_folder(thread, its.look)).await
            }
            ThreadRequest::SayTried(said) => answer(said, async |_| fine(())).await,
            ThreadRequest::PermissionOver(over) => {
                answer(over, async |over| {
                    fine(
                        self.take_outcome(thread, over.permission, over.outcome)
                            .await?,
                    )
                })
                .await
            }
            ThreadRequest::EventHappened(its) => {
                answer(its, async |its| {
                    fine(self.take_event(thread, its.wait, its.outcome).await?)
                })
                .await
            }
            ThreadRequest::EventsArrived(its) => {
                answer(its, async |its| fine(self.take_events(thread, its).await?)).await
            }
            ThreadRequest::WatchFolder(watch) => {
                answer(watch, |its| self.watch_folder(thread, its.watched)).await
            }
            ThreadRequest::SeeScreens(see) => {
                answer(see, async |see| {
                    self.0.runtime.see_screens(thread, see.after).await
                })
                .await
            }
            ThreadRequest::DrewScreen(its) => {
                answer(its, async |its| {
                    self.0
                        .runtime
                        .drew_screen(thread, &its.by, &its.id, its.drew)
                        .await
                })
                .await
            }
            ThreadRequest::UseScreen(used) => {
                answer(used, async |used| {
                    self.0
                        .runtime
                        .use_screen(thread, &used.by, &used.id, used.inputs, used.in_turn)
                        .await
                })
                .await
            }
            ThreadRequest::SuggestTitle(its) => {
                answer(its, async |its| {
                    self.suggest_title(thread, its.current.as_deref()).await
                })
                .await
            }
        }
    }

    async fn handle_thread_command(
        &self,
        thread: ThreadId,
        command: ThreadCommand,
        device: Option<DeviceId>,
    ) -> Result<Option<PutAway>, RpcError> {
        let worker = &self.0.worker;
        let done = match command {
            ThreadCommand::Send {
                id,
                content,
                from,
                artifact,
                seen,
                saw,
                reply_to,
            } => {
                let state = self.state();
                if !self.runs_threads(&state) && !worker.knows(thread, id)? {
                    let name = state.devices.get(&self.0.own).map(|own| own.name.as_str());
                    let name = name.unwrap_or("this device");
                    return Err(format!(
                        "{name} doesn't run threads anymore. You can change that in Settings > Devices"
                    )
                    .into());
                }
                let is_person =
                    meh_proto::event::Author::of(device, from.as_ref(), artifact.as_ref())
                        .is_a_person();
                let said = Said {
                    id,
                    content,
                    device: is_person.then_some(device).flatten(),
                    from,
                    artifact,
                    seen: seen.map(|upto| ClientCursor {
                        upto,
                        messages: saw,
                    }),
                    settles_new_task: false,
                    reply_to: reply_to.map(|r| *r),
                };
                worker.hear(thread, said).await?;
                if !is_person {
                    return Ok(Some(PutAway {
                        waits_for_you: worker.summary(thread)?.waits_for_you,
                        ..PutAway::default()
                    }));
                }
                Ok(())
            }
            ThreadCommand::Edit {
                message,
                content,
                edit,
            } => worker.edit(thread, message, content, edit).await,
            ThreadCommand::Remove { message } => worker.remove(thread, message).await,
            ThreadCommand::BeginEdit { message, edit } => {
                worker.begin_edit(thread, message, edit).await
            }
            ThreadCommand::LeaveEdit { message, edit } => {
                worker.leave_edit(thread, message, edit).await
            }
            ThreadCommand::SendPaused { message } => worker.send_paused(thread, message).await,
            ThreadCommand::Move { message, before } => {
                worker.move_before(thread, message, before).await
            }
            ThreadCommand::CancelWait { wait } => worker.cancel_wait(thread, wait).await,
            goal @ (ThreadCommand::EditGoal { .. }
            | ThreadCommand::ResumeGoal { .. }
            | ThreadCommand::ClearGoal { .. }) => worker.change_goal(thread, goal).await,
            ThreadCommand::StopTask { task } => worker.stop_task(thread, task).await,
            ThreadCommand::Stop if device.is_none() => worker.stop_turn_for_a_thread(thread).await,
            ThreadCommand::Stop => worker.stop_turn(thread).await,
            ThreadCommand::InterruptTurn {
                messages,
                keeps_what_runs,
            } => worker.interrupt(thread, messages, keeps_what_runs).await,
            ThreadCommand::Answer { question, answer } => {
                self.answer_question(thread, question, answer, device)
                    .await?;
                Ok(())
            }
            ThreadCommand::DismissQuestion { question } => {
                worker.dismiss_question(thread, question).await
            }
            ThreadCommand::GiveSecret { request, value } => {
                let person = device.unwrap_or(self.own());
                worker.give_secret(thread, request, value, person).await
            }
            ThreadCommand::AnswerAsThread {
                question,
                answer,
                from,
            } => {
                let own = self.own();
                worker
                    .answer_as_thread(thread, question, answer, own, from)
                    .await?;
                return Ok(Some(PutAway {
                    waits_for_you: worker.summary(thread)?.waits_for_you,
                    ..PutAway::default()
                }));
            }
            ThreadCommand::Suggestion { suggestion, act } => {
                self.act_on_suggestion(thread, suggestion, act, device)
                    .await?;
                Ok(())
            }
            ThreadCommand::Choose { choice } => worker.choose(thread, choice).await,
            ThreadCommand::Rename { title } => worker.rename(thread, title).await,
            ThreadCommand::RenameAsThread { title, .. } => {
                worker.rename_as_thread(thread, title).await
            }
            ThreadCommand::SetParent { parent } => {
                let has_parent = parent.is_some();
                worker.set_parent(thread, parent).await?;
                if has_parent {
                    let _ = self.resolve_space_for(thread).await;
                }
                Ok(())
            }
            ThreadCommand::DontResume { until_ms } => worker.dont_resume(thread, until_ms).await,
            ThreadCommand::Pin { pinned } => worker.pin(thread, pinned).await,
            ThreadCommand::Read { upto } => worker.read(thread, upto).await,
            ThreadCommand::Unread => worker.unread(thread).await,
            ThreadCommand::Archive => self.archive(thread, Archived::ByHand).await,
            ThreadCommand::ArchiveAsThread { from } => {
                worker.archive_as_thread(thread, from).await?;
                self.0.mcp_proxy.forget_thread(self, thread);
                Ok(())
            }
            ThreadCommand::Expire { archived_at_ms } => {
                return self.expire(thread, archived_at_ms).await.map(Some);
            }
            ThreadCommand::Restore => worker.restore(thread).await,
            ThreadCommand::Keep => self.keep(thread),
            ThreadCommand::LetRun { mark } => {
                self.let_run(thread, &mark, device).await?;
                Ok(())
            }
            ThreadCommand::StopTrying => self.stop_trying(thread).await,
            ThreadCommand::Note { by, note } => {
                let summary = worker.summary(thread)?;
                may_note(&summary.notes, &by, &note)?;
                match (ThreadCommand::Note { by, note }).changes(&summary) {
                    Some(noted) => worker.record(thread, noted).await,
                    None => Ok(()),
                }
            }
            ThreadCommand::Delete => match worker.delete(thread).await {
                Err(_) if worker.summary(thread).is_err() => {
                    self.report(Report::ThreadGone { thread });
                    Ok(())
                }
                Ok(()) => {
                    self.0.mcp_proxy.forget_thread(self, thread);
                    self.measures_soon();
                    Ok(())
                }
                failed => failed,
            },
        };
        done?;
        Ok(None)
    }

    pub(super) fn stream_screen(&self, asked: FollowScreen, to: String) -> Result<(), String> {
        let runtime = self.runtime_arc();
        if !runtime.has_screen(asked.thread, &asked.by, &asked.id) {
            return Err("that closed".to_owned());
        }
        let gateway_client = self.gateway_client().ok_or(NO_GATEWAY)?;
        tokio::spawn(async move {
            let Ok(ScreenStream { body, _sending }) = runtime
                .follow_screen(asked.thread, &asked.by, &asked.id, asked.takes())
                .await
            else {
                return;
            };
            gateway_client.forward_live_stream(&to, body).await;
        });
        Ok(())
    }
}

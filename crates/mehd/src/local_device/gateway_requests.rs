mod device_requests;
mod thread_requests;

use super::reporting::Session;
use crate::{gateway_transfer, log_error, store::StoreError, tools, worker::WorkerError};
use meh_daemon_common::formatting::error_string;
use meh_link::{
    api::{
        GatewayEnvelope, GatewayRequest, HeardPr, gateway_rpc,
        thread_rpc::{self, ThreadRequest},
    },
    rpc::{RpcError, RpcErrorKind, RpcResult, answer, answer_now, fine},
};
use meh_proto::event::Archived;
use serde_json::Value;
use std::{
    future::Future,
    pin::{Pin, pin},
    task::Poll,
    time::{Duration, Instant},
};
use tracing::{Instrument, Span, field::Empty};

impl Session {
    pub async fn handle_request(&self, order: GatewayEnvelope) {
        let id = order.id;
        let session = self.clone();
        let span = request_span(&order);
        let timed = order.traceparent.is_some().then(|| order.what.method());
        let mut work: Pin<Box<dyn Future<Output = RpcResult> + Send>> = Box::pin(
            async move {
                let began = Instant::now();
                let answer = session.dispatch_request(order).await;
                if let Some(method) = timed {
                    record_request_duration(&method, began.elapsed());
                }
                if answer.is_err() {
                    meh_telemetry::failed(&Span::current(), "refused");
                }
                answer
            }
            .instrument(span),
        );
        let first = std::future::poll_fn(|context| Poll::Ready(work.as_mut().poll(context))).await;
        match first {
            Poll::Ready(result) => self.answer(id, result).await,
            Poll::Pending => {
                let session = self.clone();
                tokio::spawn(async move { session.answer(id, work.await).await });
            }
        }
    }

    pub async fn reject_unknown_request(&self, order: &Value) {
        if let Some(id) = order["id"].as_u64() {
            let why = "that device's meh needs an update first";
            let failure = RpcError::new(RpcErrorKind::TooOld, why);
            self.answer(id, Err(failure)).await;
        }
    }

    async fn dispatch_request(&self, order: GatewayEnvelope) -> RpcResult {
        let (local_device, device) = (self.local_device(), order.device);
        let worker = local_device.worker();
        match order.what {
            GatewayRequest::State(state) => {
                answer(state, async |its| {
                    local_device.set_state(*its.state);
                    local_device.lets_threads_start();
                    log_error(
                        "couldn't forget what removed extensions noted",
                        local_device.forget_notes_of_removed().await,
                    );
                    fine(())
                })
                .await
            }
            GatewayRequest::Skills(skills) => answer_now(skills, |its| {
                local_device.use_skills(its.skills);
                fine(())
            }),
            GatewayRequest::Notice(notice) => answer_now(notice, |its| {
                local_device
                    .updates()
                    .take_notice(&its.notice)
                    .map_err(error_string)?;
                local_device.sync_telemetry();
                Ok::<(), String>(())
            }),
            GatewayRequest::NewestAgents(agents) => answer_now(agents, |its| {
                local_device.catalog().hear_newest(its.newest);
                fine(())
            }),
            GatewayRequest::Lend(lend) => answer_now(lend, |its| {
                local_device.set_lent_keys(its);
                local_device.describe_what_was_saved();
                local_device.lets_threads_start();
                fine(())
            }),
            GatewayRequest::TryChatGpt(trial) => {
                answer(trial, |its| local_device.try_chatgpt(its.account, its.lent)).await
            }
            GatewayRequest::LookAtFolder(look) => {
                answer(look, |its| local_device.look_at_folder(its.path)).await
            }
            GatewayRequest::MakeProject(make) => {
                answer(make, |its| local_device.make_project(its)).await
            }
            GatewayRequest::SecretsOfFound(secrets) => {
                answer(secrets, async |its| {
                    local_device.secrets_of_found(&its.found).await
                })
                .await
            }
            GatewayRequest::LookAtConnector(look) => {
                answer(look, |its| {
                    local_device.look_at_connector(its.connector, its.lent)
                })
                .await
            }
            GatewayRequest::CopyOfSkill(skill) => {
                answer(skill, |its| local_device.copy_of_a_skill(its)).await
            }
            GatewayRequest::CancelElicitation(request) => answer_now(request, |its| {
                worker.cancel_elicitation(its);
                fine(())
            }),
            GatewayRequest::Elicit(request) => {
                answer(request, async |its| fine(worker.elicit(its).await)).await
            }
            GatewayRequest::DescribeConnector(describe) => answer_now(describe, |its| {
                local_device.describe_connector(its.connector)
            }),
            GatewayRequest::TakeOver(take) => {
                let (home, worker) = (local_device.home(), local_device.worker());
                let client = local_device.gateway_client();
                answer(take, |its| {
                    gateway_transfer::take_over(home, worker, client, its)
                })
                .await
            }
            GatewayRequest::Moved(moved) => answer_now(moved, |_| fine(())),
            GatewayRequest::Pr(pr) => {
                answer(pr, async |gateway_rpc::Pr { pr, looked_for }| {
                    local_device.take_prs(&[HeardPr { pr, looked_for }]).await
                })
                .await
            }
            GatewayRequest::Prs(prs) => {
                answer(prs, async |its| local_device.take_prs(&its.each).await).await
            }
            GatewayRequest::Checked(checked) => {
                answer(checked, async |its| {
                    local_device
                        .hears_of_a_build(its.at_ms, its.is)
                        .await
                        .map_err(error_string)
                })
                .await
            }
            GatewayRequest::Others(others) => answer_now(others, |its| {
                local_device.0.others.send_modify(|all| {
                    all.insert(its.thread, its);
                });
                fine(())
            }),
            GatewayRequest::FoundPr(found) => {
                answer(found, async |its| {
                    local_device.take_pr(its.thread, &its.pr).await
                })
                .await
            }
            GatewayRequest::Start(start) => {
                pin!(answer(start, |its| local_device.starts(its, device))).await
            }
            GatewayRequest::StartInSandbox(asked) => {
                pin!(answer(asked, |its| local_device.starts(its.start, device))).await
            }
            GatewayRequest::Thread(gateway_rpc::Thread {
                thread,
                mut command,
                parcel,
            }) => {
                let Some(parcel) = parcel else {
                    return local_device
                        .handle_thread_request(thread, command, device)
                        .await;
                };
                pin!(local_device.attach_transfer_to_message(thread, &mut command, &parcel))
                    .await?;
                let answer =
                    pin!(local_device.handle_thread_request(thread, command, device)).await;
                if answer.is_err() {
                    local_device.home().files().forget_parcel(thread, parcel.id);
                }
                answer
            }
            GatewayRequest::Worker(gateway_rpc::Worker { command }) => {
                local_device.handle_device_command(command).await
            }
            GatewayRequest::ShowScreen(show) => {
                answer_now(show, |its| local_device.stream_screen(its.screen, its.to))
            }
            GatewayRequest::ConnectToPort(connect) => {
                answer(connect, |its| local_device.connect_to_port(its)).await
            }
            GatewayRequest::Read(read) => answer_now(read, |its| {
                if its.brief {
                    return fine(worker.after(its.thread, its.after, its.limit)?);
                }
                fine(worker.opened_after(its.thread, its.after, its.limit)?)
            }),
            GatewayRequest::Turns(turns) => answer_now(turns, |its| {
                worker.turn_page(its.thread, its.before, its.limit)
            }),
            GatewayRequest::Turn(turn) => answer_now(turn, |its| worker.turn(its.thread, its.at)),
            GatewayRequest::WidgetSteps(steps) => answer_now(steps, |its| {
                worker.widget_steps(its.thread, its.first, its.last, &its.tools, its.limit)
            }),
            GatewayRequest::Trail(trail) => answer_now(trail, |its| worker.trail(its.thread)),
            GatewayRequest::Things(things) => answer_now(things, |its| {
                worker
                    .look_up(|reads| reads.artifacts(its.thread, &its.words, its.before, its.limit))
            }),
            GatewayRequest::FindInThread(find) => {
                let worker = worker.clone();
                answer(find, async |its| {
                    let find = move || worker.find_in_thread(its.thread, &its.words, its.after);
                    meh_telemetry::blocking(find)
                        .await
                        .map_err(error_string)?
                        .map_err(error_string)
                })
                .await
            }
            GatewayRequest::SendFile(send) => answer(send, |its| local_device.send_file(its)).await,
            GatewayRequest::Answered(answered) => answer_now(answered, |its| {
                local_device.resolve_query(its.ask, Some(its.result));
                fine(())
            }),
            GatewayRequest::Describe(describe) => {
                answer(describe, |its| {
                    tools::describe(local_device, its.thread, its.limit, its.at, its.text_offset)
                })
                .await
            }
            GatewayRequest::Search(search) => answer_now(search, |its| {
                worker.search_in(&its.search, its.targets.as_deref())
            }),
            GatewayRequest::Commits(commits) => {
                answer(commits, |its| local_device.pack_thread_commits(its.thread)).await
            }
            GatewayRequest::Finished(finished) => {
                pin!(answer(finished, |its| {
                    local_device.receive_subthread_notification(its.finished)
                }))
                .await
            }
            GatewayRequest::Spaces(spaces) => {
                answer(spaces, async |its| {
                    fine(local_device.use_space_inputs(its.spaces).await?)
                })
                .await
            }
            GatewayRequest::StartSpace(start) => {
                pin!(answer(start, |its| local_device.start_space(its, device))).await
            }
            GatewayRequest::SurfaceArtifactDiagnostic(asked) => {
                answer(asked, async |its| {
                    local_device
                        .surface_artifact_diagnostic(
                            its.thread,
                            its.artifact,
                            &its.name,
                            its.version,
                            &its.diagnostic,
                        )
                        .await
                        .map_err(RpcError::from)
                })
                .await
            }
            GatewayRequest::ArchiveWithParent(archive) => {
                answer(archive, |its| {
                    local_device.archive(its.thread, Archived::WithParent)
                })
                .await
            }
            GatewayRequest::Watch(watch) => {
                answer(watch, |its| async move {
                    self.watches(its.thread, its.watch).await;
                    fine(())
                })
                .await
            }
        }
    }
}

impl From<WorkerError> for RpcError {
    fn from(error: WorkerError) -> Self {
        let kind = match &error {
            WorkerError::Refuses(why) => return (*why).into(),
            WorkerError::Store(StoreError::NoThread) => RpcErrorKind::NoThread,
            WorkerError::Deleted => RpcErrorKind::Gone,
            WorkerError::Taken => RpcErrorKind::Taken,
            _ => RpcErrorKind::Other,
        };
        Self::new(kind, error.to_string())
    }
}

fn record_request_duration(method: &str, took: Duration) {
    if !meh_telemetry::is_untraced(method) {
        let about = [("rpc.method", method)];
        meh_telemetry::timed("rpc.server.call.duration", took, &about);
    }
}

fn request_span(order: &GatewayEnvelope) -> Span {
    if order.traceparent.is_none() {
        return Span::none();
    }
    let method = order.what.method();
    let panel = match &order.what {
        GatewayRequest::Thread(gateway_rpc::Thread {
            command: ThreadRequest::Panel(thread_rpc::Panel { panel, .. }),
            ..
        }) => Some(panel.as_str()),
        _ => None,
    };
    tracing::info_span!(
        "rpc",
        sentry.op = "rpc.server",
        sentry.name = method,
        sentry.trace = meh_telemetry::resume(order.traceparent.as_deref()),
        otel.kind = "server",
        otel.status_code = Empty,
        "error.type" = Empty,
        rpc.system.name = "meh",
        rpc.method = method,
        meh.panel = panel,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_worker;
    use meh_link::api::gateway_rpc::Lend;

    #[tokio::test]
    async fn threads_start_only_after_keys_and_state_arrive() {
        let state = || gateway_rpc::State {
            state: Box::default(),
        };
        let both: [[GatewayRequest; 2]; 2] = [
            [Lend::nothing().into(), state().into()],
            [state().into(), Lend::nothing().into()],
        ];
        for orders in both {
            let folder = meh_testing::TestDir::new();
            let local_device = test_worker::local_device(&folder);
            let (session, _reports) = local_device.open(None).await;
            for (id, what) in (1..).zip(orders) {
                assert!(!local_device.worker().has_heard_of_accounts());
                let order = GatewayEnvelope {
                    id,
                    device: None,
                    traceparent: None,
                    what,
                };
                session.handle_request(order).await;
            }
            assert!(local_device.worker().has_heard_of_accounts());
        }
    }
}

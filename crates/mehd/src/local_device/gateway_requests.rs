mod device_requests;
mod thread_requests;

use super::reporting::Session;
use crate::{gateway_transfer, log_error, store::StoreError, tools, worker::WorkerError};
use meh_daemon_common::formatting::error_string;
use meh_link::{
    api::{
        HeardPr, Order, What,
        for_thread::{self, ForThread},
        order,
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
    pub async fn handle_request(&self, order: Order) {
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

    async fn dispatch_request(&self, order: Order) -> RpcResult {
        let (local_device, device) = (self.local_device(), order.device);
        let worker = local_device.worker();
        match order.what {
            What::State(state) => {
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
            What::Skills(skills) => answer_now(skills, |its| {
                local_device.use_skills(its.skills);
                fine(())
            }),
            What::Notice(notice) => answer_now(notice, |its| {
                local_device
                    .updates()
                    .take_notice(&its.notice)
                    .map_err(error_string)
            }),
            What::NewestAgents(agents) => answer_now(agents, |its| {
                local_device.catalog().hear_newest(its.newest);
                fine(())
            }),
            What::Lend(lend) => answer_now(lend, |its| {
                local_device.set_lent_keys(its);
                local_device.describe_what_was_saved();
                local_device.lets_threads_start();
                fine(())
            }),
            What::TryChatGpt(trial) => {
                answer(trial, |its| local_device.try_chatgpt(its.account, its.lent)).await
            }
            What::LookAtFolder(look) => {
                answer(look, |its| local_device.look_at_folder(its.path)).await
            }
            What::MakeProject(make) => answer(make, |its| local_device.make_project(its)).await,
            What::SecretsOfFound(secrets) => {
                answer(secrets, async |its| {
                    local_device.secrets_of_found(&its.found).await
                })
                .await
            }
            What::LookAtConnector(look) => {
                answer(look, |its| {
                    local_device.look_at_connector(its.connector, its.lent)
                })
                .await
            }
            What::CopyOfSkill(skill) => {
                answer(skill, |its| local_device.copy_of_a_skill(its)).await
            }
            What::CancelElicitation(request) => answer_now(request, |its| {
                worker.cancel_elicitation(its);
                fine(())
            }),
            What::Elicit(request) => {
                answer(request, async |its| fine(worker.elicit(its).await)).await
            }
            What::DescribeConnector(describe) => answer_now(describe, |its| {
                local_device.describe_connector(its.connector)
            }),
            What::TakeOver(take) => {
                let (home, worker) = (local_device.home(), local_device.worker());
                let client = local_device.gateway_client();
                answer(take, |its| {
                    gateway_transfer::take_over(home, worker, client, its)
                })
                .await
            }
            What::Moved(moved) => answer_now(moved, |_| fine(())),
            What::Pr(pr) => {
                answer(pr, async |order::Pr { pr, looked_for }| {
                    local_device.take_prs(&[HeardPr { pr, looked_for }]).await
                })
                .await
            }
            What::Prs(prs) => answer(prs, async |its| local_device.take_prs(&its.each).await).await,
            What::Checked(checked) => {
                answer(checked, async |its| {
                    local_device
                        .hears_of_a_build(its.at_ms, its.is)
                        .await
                        .map_err(error_string)
                })
                .await
            }
            What::Others(others) => answer_now(others, |its| {
                local_device.0.others.send_modify(|all| {
                    all.insert(its.thread, its);
                });
                fine(())
            }),
            What::FoundPr(found) => {
                answer(found, async |its| {
                    local_device.take_pr(its.thread, &its.pr).await
                })
                .await
            }
            What::Start(start) => pin!(answer(start, |its| local_device.starts(its, device))).await,
            What::StartInSandbox(asked) => {
                pin!(answer(asked, |its| local_device.starts(its.start, device))).await
            }
            What::Thread(order::Thread {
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
            What::Worker(order::Worker { command }) => {
                local_device.handle_device_command(command).await
            }
            What::ShowScreen(show) => {
                answer_now(show, |its| local_device.stream_screen(its.screen, its.to))
            }
            What::Read(read) => answer_now(read, |its| {
                if its.brief {
                    return fine(worker.after(its.thread, its.after, its.limit)?);
                }
                fine(worker.opened_after(its.thread, its.after, its.limit)?)
            }),
            What::Turns(turns) => answer_now(turns, |its| {
                worker.turn_page(its.thread, its.before, its.limit)
            }),
            What::Turn(turn) => answer_now(turn, |its| worker.turn(its.thread, its.at)),
            What::WidgetSteps(steps) => answer_now(steps, |its| {
                worker.widget_steps(its.thread, its.first, its.last, &its.tools, its.limit)
            }),
            What::Trail(trail) => answer_now(trail, |its| worker.trail(its.thread)),
            What::Things(things) => answer_now(things, |its| {
                worker
                    .look_up(|reads| reads.artifacts(its.thread, &its.words, its.before, its.limit))
            }),
            What::SendFile(send) => answer(send, |its| local_device.send_file(its)).await,
            What::Answered(answered) => answer_now(answered, |its| {
                local_device.resolve_query(its.ask, Some(its.result));
                fine(())
            }),
            What::Describe(describe) => {
                answer(describe, |its| {
                    tools::describe(local_device, its.thread, its.limit, its.at, its.text_offset)
                })
                .await
            }
            What::Search(search) => answer_now(search, |its| worker.search(&its.search)),
            What::Commits(commits) => {
                answer(commits, |its| local_device.pack_thread_commits(its.thread)).await
            }
            What::Finished(finished) => {
                pin!(answer(finished, |its| {
                    local_device.receive_subthread_notification(its.finished)
                }))
                .await
            }
            What::ArchiveWithParent(archive) => {
                answer(archive, |its| {
                    local_device.archive(its.thread, Archived::WithParent)
                })
                .await
            }
            What::Watch(watch) => {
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

fn request_span(order: &Order) -> Span {
    if order.traceparent.is_none() {
        return Span::none();
    }
    let method = order.what.method();
    let panel = match &order.what {
        What::Thread(order::Thread {
            command: ForThread::Panel(for_thread::Panel { panel, .. }),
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
    use meh_link::api::order::Lend;

    #[tokio::test]
    async fn threads_start_only_after_keys_and_state_arrive() {
        let state = || order::State {
            state: Box::default(),
        };
        let both: [[What; 2]; 2] = [
            [Lend::nothing().into(), state().into()],
            [state().into(), Lend::nothing().into()],
        ];
        for orders in both {
            let folder = meh_testing::TestDir::new();
            let local_device = test_worker::local_device(&folder);
            let (session, _reports) = local_device.open(None).await;
            for (id, what) in (1..).zip(orders) {
                assert!(!local_device.worker().has_heard_of_accounts());
                let order = Order {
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

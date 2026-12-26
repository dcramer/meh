mod for_threads;
mod for_workers;

use super::reporting::Session;
use crate::{
    formatting::error_string, gateway_transfer, log_error, store::StoreError, tools,
    worker::WorkerError,
};
use meh_link::{
    answer::{Answer, Failure, FailureKind, answer, answer_now, fine},
    api::{
        HeardPr, Order, What,
        for_thread::{self, ForThread},
        order,
    },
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
    pub async fn take(&self, order: Order) {
        let id = order.id;
        let session = self.clone();
        let span = asked(&order);
        let timed = order.traceparent.is_some().then(|| order.what.method());
        let mut work: Pin<Box<dyn Future<Output = Answer> + Send>> = Box::pin(
            async move {
                let began = Instant::now();
                let answer = session.carry_out(order).await;
                if let Some(method) = timed {
                    answered_within(&method, began.elapsed());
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

    pub async fn refuse(&self, order: &Value) {
        if let Some(id) = order["id"].as_u64() {
            let why = "that device's meh needs an update first";
            let failure = Failure::new(FailureKind::TooOld, why);
            self.answer(id, Err(failure)).await;
        }
    }

    async fn carry_out(&self, order: Order) -> Answer {
        let (outpost, device) = (self.outpost(), order.device);
        let worker = outpost.worker();
        match order.what {
            What::State(state) => {
                answer(state, async |its| {
                    outpost.set_state(*its.state);
                    outpost.lets_threads_start();
                    log_error(
                        "couldn't forget what removed extensions noted",
                        outpost.forget_notes_of_removed().await,
                    );
                    fine(())
                })
                .await
            }
            What::Skills(skills) => answer_now(skills, |its| {
                outpost.use_skills(its.skills);
                fine(())
            }),
            What::Notice(notice) => answer_now(notice, |its| {
                outpost
                    .updates()
                    .take_notice(&its.notice)
                    .map_err(error_string)
            }),
            What::NewestAgents(agents) => answer_now(agents, |its| {
                outpost.catalog().hear_newest(its.newest);
                fine(())
            }),
            What::Lend(lend) => answer_now(lend, |its| {
                outpost.set_lent(its);
                outpost.describe_what_was_saved();
                outpost.lets_threads_start();
                fine(())
            }),
            What::TryChatGpt(trial) => {
                answer(trial, |its| outpost.try_chatgpt(its.account, its.lent)).await
            }
            What::LookAtFolder(look) => answer(look, |its| outpost.look_at_folder(its.path)).await,
            What::MakeProject(make) => answer(make, |its| outpost.make_project(its)).await,
            What::SecretsOfFound(secrets) => {
                answer(secrets, async |its| {
                    outpost.secrets_of_found(&its.found).await
                })
                .await
            }
            What::LookAtConnector(look) => {
                answer(look, |its| {
                    outpost.look_at_connector(its.connector, its.lent)
                })
                .await
            }
            What::CopyOfSkill(skill) => answer(skill, |its| outpost.copy_of_a_skill(its)).await,
            What::DescribeConnector(describe) => {
                answer_now(describe, |its| outpost.describe_connector(its.connector))
            }
            What::TakeOver(take) => {
                let (home, worker) = (outpost.home(), outpost.worker());
                let client = outpost.gateway_client();
                answer(take, |its| {
                    gateway_transfer::take_over(home, worker, client, its)
                })
                .await
            }
            What::Moved(moved) => answer_now(moved, |_| fine(())),
            What::Pr(pr) => {
                answer(pr, async |order::Pr { pr, looked_for }| {
                    outpost.take_prs(&[HeardPr { pr, looked_for }]).await
                })
                .await
            }
            What::Prs(prs) => answer(prs, async |its| outpost.take_prs(&its.each).await).await,
            What::Checked(checked) => {
                answer(checked, async |its| {
                    outpost
                        .hears_of_a_build(its.at_ms, its.is)
                        .await
                        .map_err(error_string)
                })
                .await
            }
            What::Others(others) => answer_now(others, |its| {
                outpost.0.others.send_modify(|all| {
                    all.insert(its.thread, its);
                });
                fine(())
            }),
            What::FoundPr(found) => {
                answer(found, async |its| {
                    outpost.take_pr(its.thread, &its.pr).await
                })
                .await
            }
            What::Start(start) => pin!(answer(start, |its| outpost.starts(its, device))).await,
            What::StartInSandbox(asked) => {
                pin!(answer(asked, |its| outpost.starts(its.start, device))).await
            }
            What::Thread(order::Thread {
                thread,
                mut command,
                parcel,
            }) => {
                let Some(parcel) = parcel else {
                    return outpost.asked_of_thread(thread, command, device).await;
                };
                pin!(outpost.with_its_files(thread, &mut command, &parcel)).await?;
                let answer = pin!(outpost.asked_of_thread(thread, command, device)).await;
                if answer.is_err() {
                    outpost.home().files().forget_parcel(thread, parcel.id);
                }
                answer
            }
            What::Worker(order::Worker { command }) => outpost.own_command(command).await,
            What::ShowScreen(show) => {
                answer_now(show, |its| outpost.show_screen(its.screen, its.to))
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
            What::Trail(trail) => answer_now(trail, |its| worker.trail(its.thread)),
            What::Things(things) => answer_now(things, |its| {
                worker
                    .look_up(|reads| reads.artifacts(its.thread, &its.words, its.before, its.limit))
            }),
            What::SendFile(send) => answer(send, |its| outpost.send_file(its)).await,
            What::Answered(answered) => answer_now(answered, |its| {
                outpost.answered(its.ask, Some(its.result));
                fine(())
            }),
            What::Describe(describe) => {
                answer(describe, |its| {
                    tools::describe(outpost, its.thread, its.limit, its.at)
                })
                .await
            }
            What::Search(search) => answer_now(search, |its| worker.search(&its.search)),
            What::Commits(commits) => answer(commits, |its| outpost.commits(its.thread)).await,
            What::Finished(finished) => {
                pin!(answer(finished, |its| {
                    outpost.receive_subthread_notification(its.finished)
                }))
                .await
            }
            What::ArchiveWithParent(archive) => {
                answer(archive, |its| {
                    outpost.archive(its.thread, Archived::WithParent)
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

impl From<WorkerError> for Failure {
    fn from(error: WorkerError) -> Self {
        let kind = match &error {
            WorkerError::Refuses(why) => return (*why).into(),
            WorkerError::Store(StoreError::NoThread) => FailureKind::NoThread,
            WorkerError::Deleted => FailureKind::Gone,
            WorkerError::Taken => FailureKind::Taken,
            _ => FailureKind::Other,
        };
        Self::new(kind, error.to_string())
    }
}

fn answered_within(method: &str, took: Duration) {
    if !meh_telemetry::is_untraced(method) {
        let about = [("rpc.method", method)];
        meh_telemetry::timed("rpc.server.call.duration", took, &about);
    }
}

fn asked(order: &Order) -> Span {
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
    async fn threads_start_only_once_both_the_keys_and_the_profiles_are_here() {
        let state = || order::State {
            state: Box::default(),
        };
        let both: [[What; 2]; 2] = [
            [Lend::nothing().into(), state().into()],
            [state().into(), Lend::nothing().into()],
        ];
        for orders in both {
            let folder = meh_testing::Folder::new();
            let outpost = test_worker::outpost(&folder);
            let (session, _reports) = outpost.open(None).await;
            for (id, what) in (1..).zip(orders) {
                assert!(!outpost.worker().has_heard_of_accounts());
                let order = Order {
                    id,
                    device: None,
                    traceparent: None,
                    what,
                };
                session.take(order).await;
            }
            assert!(outpost.worker().has_heard_of_accounts());
        }
    }
}

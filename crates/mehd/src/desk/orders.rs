mod for_threads;
mod for_workers;

use super::reporting::Session;
use crate::{log_error, moving, store::StoreError, tools, words::say, worker::WorkerError};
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
        let (desk, device) = (self.desk(), order.device);
        let worker = desk.worker();
        match order.what {
            What::State(state) => {
                answer(state, async |its| {
                    desk.set_state(*its.state);
                    desk.lets_threads_start();
                    log_error(
                        "couldn't forget what removed extensions noted",
                        desk.forget_notes_of_removed().await,
                    );
                    fine(())
                })
                .await
            }
            What::Skills(skills) => answer_now(skills, |its| {
                desk.use_skills(its.skills);
                fine(())
            }),
            What::Notice(notice) => answer_now(notice, |its| {
                desk.updates().take_notice(&its.notice).map_err(say)
            }),
            What::NewestAgents(agents) => answer_now(agents, |its| {
                desk.catalog().hear_newest(its.newest);
                fine(())
            }),
            What::Lend(lend) => answer_now(lend, |its| {
                desk.set_lent(its);
                desk.describe_what_was_saved();
                desk.lets_threads_start();
                fine(())
            }),
            What::TryChatGpt(trial) => {
                answer(trial, |its| desk.try_chatgpt(its.account, its.lent)).await
            }
            What::LookAtFolder(look) => answer(look, |its| desk.look_at_folder(its.path)).await,
            What::MakeProject(make) => answer(make, |its| desk.make_project(its)).await,
            What::SecretsOfFound(secrets) => {
                answer(secrets, async |its| desk.secrets_of_found(&its.found).await).await
            }
            What::LookAtConnector(look) => {
                answer(look, |its| desk.look_at_connector(its.connector, its.lent)).await
            }
            What::CopyOfSkill(skill) => answer(skill, |its| desk.copy_of_a_skill(its)).await,
            What::DescribeConnector(describe) => {
                answer_now(describe, |its| desk.describe_connector(its.connector))
            }
            What::TakeOver(take) => answer(take, |its| moving::take_over(desk, its)).await,
            What::Moved(moved) => answer_now(moved, |_| fine(())),
            What::Pr(pr) => {
                answer(pr, async |order::Pr { pr, looked_for }| {
                    desk.take_prs(&[HeardPr { pr, looked_for }]).await
                })
                .await
            }
            What::Prs(prs) => answer(prs, async |its| desk.take_prs(&its.each).await).await,
            What::Checked(checked) => {
                answer(checked, async |its| {
                    desk.hears_of_a_build(its.at_ms, its.is).await.map_err(say)
                })
                .await
            }
            What::Others(others) => answer_now(others, |its| {
                desk.0.others.send_modify(|all| {
                    all.insert(its.thread, its);
                });
                fine(())
            }),
            What::FoundPr(found) => {
                answer(found, async |its| desk.take_pr(its.thread, &its.pr).await).await
            }
            What::Start(start) => pin!(answer(start, |its| desk.starts(its, device))).await,
            What::StartInSandbox(asked) => {
                pin!(answer(asked, |its| desk.starts(its.start, device))).await
            }
            What::Thread(order::Thread {
                thread,
                mut command,
                parcel,
            }) => {
                let Some(parcel) = parcel else {
                    return desk.asked_of_thread(thread, command, device).await;
                };
                pin!(desk.with_its_files(thread, &mut command, &parcel)).await?;
                let answer = pin!(desk.asked_of_thread(thread, command, device)).await;
                if answer.is_err() {
                    desk.home().files().forget_parcel(thread, parcel.id);
                }
                answer
            }
            What::Worker(order::Worker { command }) => desk.own_command(command).await,
            What::ShowScreen(show) => answer_now(show, |its| desk.show_screen(its.screen, its.to)),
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
                worker.look_up(|reads| reads.things(its.thread, &its.words, its.before, its.limit))
            }),
            What::SendFile(send) => answer(send, |its| desk.send_file(its)).await,
            What::Answered(answered) => answer_now(answered, |its| {
                desk.answered(its.ask, Some(its.result));
                fine(())
            }),
            What::Describe(describe) => {
                answer(describe, |its| {
                    tools::describe(desk, its.thread, its.limit, its.at)
                })
                .await
            }
            What::Search(search) => answer_now(search, |its| worker.search(&its.search)),
            What::Commits(commits) => answer(commits, |its| desk.commits(its.thread)).await,
            What::Finished(finished) => {
                pin!(answer(finished, |its| desk.take_news(its.finished))).await
            }
            What::ArchiveWithParent(archive) => {
                answer(archive, |its| {
                    desk.archive(its.thread, Archived::WithParent)
                })
                .await
            }
            What::Watch(watch) => answer_now(watch, |its| {
                self.watches(its.thread, its.watch);
                fine(())
            }),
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
    if !meh_telemetry::waits_for_news(method) {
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
    use crate::no_agents;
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
            let desk = no_agents::desk(&folder);
            let (session, _reports) = desk.open(None).await;
            for (id, what) in (1..).zip(orders) {
                assert!(!desk.worker().has_heard_of_accounts());
                let order = Order {
                    id,
                    device: None,
                    traceparent: None,
                    what,
                };
                session.take(order).await;
            }
            assert!(desk.worker().has_heard_of_accounts());
        }
    }
}

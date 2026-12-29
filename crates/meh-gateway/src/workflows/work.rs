use crate::{
    Gateway, View,
    base::work::{Begun, End, Failed},
    components::{skills, updates},
    now_ms,
    workflows::{follow, lending, permissions, threads::follow_their_pull_requests},
};
use meh_link::{api::background_jobs::JobKind, rpc::RpcError};
use std::time::Duration;
use tokio::time::{sleep, timeout};
use tracing::Instrument;

const TOO_SLOW: &str = "that took too long, so meh gave up";
const BROKE: &str = "something in meh broke while it did that";

pub async fn works(gateway: Gateway) {
    let wakes = gateway.with(|core| core.view().work(|work| work.wakes()));
    loop {
        let rests = gateway.with(|core| begin(&gateway, &mut core.view()));
        tokio::select! {
            () = wakes.notified() => {}
            () = sleep(rests.unwrap_or_default()), if rests.is_some() => {}
        }
    }
}

fn begin(gateway: &Gateway, view: &mut View) -> Option<Duration> {
    if !view.is_the_gateway() {
        return None;
    }
    let now = now_ms();
    for begun in view.work(|work| work.begin(gateway, now)) {
        run(gateway.clone(), view, begun);
    }
    view.work(|work| work.rests(now))
}

fn broke(why: &str) -> Failed {
    RpcError::from(why).into()
}

fn run(gateway: Gateway, view: &mut View, begun: Begun) {
    let Begun { key, limit, runs } = begun;
    let running = tokio::spawn(timeout(limit, runs).in_current_span());
    let stops = running.abort_handle();
    view.work(|work| work.began(&key, stops));
    let ends = async move {
        let end = match running.await {
            Ok(Ok(did)) => End::Did(did),
            Ok(Err(_)) => End::Did(Err(broke(TOO_SLOW))),
            Err(error) if error.is_cancelled() => End::Stopped,
            Err(error) => {
                meh_telemetry::report!(error, "background work broke");
                End::Did(Err(broke(BROKE)))
            }
        };
        gateway.with(|core| {
            let mut view = core.view();
            view.work(|work| work.ended(&key, end, now_ms()));
            follow::github(&mut view);
            match key.of {
                JobKind::SignIns => lending::lend(&mut view),
                JobKind::Builds => updates::changed(&mut view),
                JobKind::Skills => updates::changed(&mut view),
                JobKind::SkillPacks => skills::shows(&mut view),
                JobKind::ExtensionRepositories => permissions::follow(&mut view),
                JobKind::PullRequests => follow_their_pull_requests(core),
                _ => {}
            }
        });
    };
    tokio::spawn(ends.in_current_span());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        base::work::{Did, Every, Job},
        bench::Bench,
    };
    use meh_link::api::background_jobs::JobKey;

    async fn breaks(_: Gateway, which: String) -> Did {
        assert_ne!(which, "breaks");
        std::future::pending().await
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_breaks_or_takes_too_long_has_failed_and_others_go_on() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let working = tokio::spawn(gateway.clone().works());
        for which in ["breaks", "slow"] {
            let job = Job {
                key: JobKey::new(JobKind::Unknown, which),
                every: Every::ONLY_WHEN_ASKED,
                last_ms: None,
                limit: Duration::from_secs(60),
                is_shown: true,
            };
            let mut core = gateway.core();
            core.view().work(|work| {
                let key = job.key.clone();
                work.want(job, breaks);
                work.again(&key);
            });
        }
        for (which, why) in [("breaks", BROKE), ("slow", TOO_SLOW)] {
            let key = JobKey::new(JobKind::Unknown, which);
            let trouble = async || gateway.index().work[&key].trouble.clone();
            let trouble = meh_testing::until(trouble, Option::is_some).await;
            assert_eq!(trouble.as_deref(), Some(why));
        }
        working.abort();
    }
}

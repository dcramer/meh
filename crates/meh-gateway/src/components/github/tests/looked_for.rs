use super::*;
use meh_link::api::gateway_rpc;

const FIRST_LOOKED_MS: u64 = 40_000;

struct Waiting {
    github: Pretend,
    bench: Bench,
    worker: Worker,
    thread: ThreadId,
}

fn waits(at: u64) -> Summary {
    let mut summary = with(1, Some(Awaited::Checks { pr: None }));
    summary.waits[0].id = wait(at);
    summary
}

fn wait(at: u64) -> WaitId {
    format!("{at:026}").parse().unwrap()
}

impl Waiting {
    async fn for_nothing_yet() -> Self {
        let github = Pretend::starts().await;
        github.set(|seen| seen.title = "it was so".into());
        let bench = github.bench();
        has_a_project(&bench);
        let worker = Worker::joins(&bench.gateway, 2);
        let thread = ThreadId::made_at(1);
        lists(&bench, &worker, vec![(thread, with(1, None))]);
        is_signed_in(&bench, now_ms() + 8 * HOUR);
        is_shown(&bench, 1, "it was so").await;
        let its = Self {
            github,
            bench,
            worker,
            thread,
        };
        its.rests().await;
        its
    }

    async fn rests(&self) {
        let key = JobKey::new(meh_link::api::background_jobs::JobKind::PullRequests, "");
        let is_looking = async || {
            let gateway = &self.bench.gateway;
            gateway.with(|core| core.view().work(|work| work.joins(&key)).is_some())
        };
        meh_testing::until(is_looking, |is_looking| !is_looking).await;
    }

    fn looked(&self, ago_ms: u64) {
        self.bench.gateway.with(|core| {
            let mut view = core.view();
            let looked = &mut view.mine_mut::<State>().pulls.looked;
            looked.insert(id(1), now_ms() - ago_ms);
            plan(&mut view);
        });
    }

    fn is(&self, summary: Summary) {
        let report = Report::Thread {
            thread: self.thread,
            project: ProjectId::made_at(1),
            summary: Box::new(summary),
        };
        self.worker.reports(&self.bench.gateway, report);
    }

    async fn is_told_it_was_looked_for(&mut self, waits: &[WaitId]) {
        let wanted = BTreeMap::from([(self.thread, waits.to_vec())]);
        let is_it = |what: &GatewayRequest| matches!(what, GatewayRequest::Pr(gateway_rpc::Pr { looked_for, .. }) if *looked_for == wanted);
        self.worker.is_asked(is_it).await;
    }
}

#[tokio::test]
async fn a_new_wait_is_looked_for_at_once_and_its_device_hears_it_though_nothing_changed() {
    let mut its = Waiting::for_nothing_yet().await;
    its.looked(FIRST_LOOKED_MS);
    assert_eq!(its.github.asked().len(), 1);
    its.is(waits(1));
    its.is_told_it_was_looked_for(&[wait(1)]).await;
    its.rests().await;
    assert_eq!(its.github.asked().len(), 2);

    its.is(waits(2));
    its.is(waits(3));
    its.rests().await;
    assert_eq!(its.github.asked().len(), 2, "it was just looked at");
    its.looked(FIRST_LOOKED_MS);
    its.is_told_it_was_looked_for(&[wait(3)]).await;
    its.rests().await;
    assert_eq!(its.github.asked().len(), 3, "one look for both");
    its.looked(FIRST_LOOKED_MS);
    its.rests().await;
    assert_eq!(its.github.asked().len(), 3, "from now on it's as usual");
}

#[tokio::test]
async fn a_device_that_was_away_hears_what_was_looked_for_meanwhile() {
    let mut its = Waiting::for_nothing_yet().await;
    let other = Worker::joins(&its.bench.gateway, 3);
    let of_another = vec![(ThreadId::made_at(2), waits(9))];
    its.is(waits(1));
    lists(&its.bench, &other, of_another);
    its.bench.gateway.unlink(its.worker.id, its.worker.link);
    its.looked(FIRST_LOOKED_MS);
    let looks = async || its.github.asked().len();
    meh_testing::until(looks, |looks| *looks == 2).await;
    its.rests().await;
    its.worker.comes_back(&its.bench.gateway);
    lists(&its.bench, &its.worker, vec![(its.thread, waits(1))]);
    its.is_told_it_was_looked_for(&[wait(1)]).await;
}

#[tokio::test]
async fn a_device_that_asks_again_and_again_gets_what_was_just_looked_at() {
    let its = Waiting::for_nothing_yet().await;
    let (gateway, worker) = (&its.bench.gateway, its.worker.id);
    let id = id(1);
    for _ in 0..3 {
        let known = that_a_device_asks_for(gateway, worker, &id, Duration::ZERO).await;
        assert_eq!(known.unwrap().is.title, "it was so");
    }
    assert_eq!(its.github.asked().len(), 1);
}

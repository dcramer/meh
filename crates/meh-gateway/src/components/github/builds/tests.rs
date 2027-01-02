use super::{
    super::tests::{HOUR, LaterPages, Pretend, has_a_project, is_signed_in, with},
    *,
};
use crate::shared::error::Error;
use crate::{
    now_ms,
    test_harness::{Bench, Worker},
};
use meh_link::api::{GatewayRequest, Report};
use meh_proto::{
    ci_watch::{BuildStatus, WatchTarget},
    event::{Awaited, Checks, Wait},
    id::{ProjectId, ThreadId, WaitId},
    pr::PrId,
};
use serde_json::{Value, json};

struct Watching {
    github: Pretend,
    bench: Bench,
    worker: Worker,
}

fn commit(of: char) -> WatchTarget {
    WatchTarget::commit("acme/api", &of.to_string().repeat(40)).unwrap()
}

fn run(repository: &str) -> WatchTarget {
    let run = format!("https://github.com/{repository}/actions/runs/7");
    WatchTarget::of_url(&run).unwrap()
}

fn check(name: &str, conclusion: Option<&str>) -> Value {
    let status = if conclusion.is_some() {
        "COMPLETED"
    } else {
        "IN_PROGRESS"
    };
    json!({"__typename": "CheckRun", "name": name, "status": status, "conclusion": conclusion})
}

impl Watching {
    async fn begins() -> Self {
        let github = Pretend::starts().await;
        let bench = github.bench();
        has_a_project(&bench);
        let worker = Worker::joins(&bench.gateway, 2);
        is_signed_in(&bench, now_ms() + 8 * HOUR);
        Self {
            github,
            bench,
            worker,
        }
    }

    fn waits_for(&self, all: &[WatchTarget]) {
        let mut summary = with(1, None);
        summary.pr = None;
        let wait = |of: &WatchTarget| Wait {
            id: WaitId::made_at(now_ms()),
            what: Awaited::Build { of: of.clone() },
            text: of.to_string(),
            until_ms: u64::MAX,
            has_deadline: false,
            is_automatic: false,
            auto_track: Default::default(),
        };
        summary.waits = all.iter().map(wait).collect();
        let report = Report::Thread {
            thread: ThreadId::made_at(1),
            target: ProjectId::made_at(1).into(),
            summary: Box::new(summary),
        };
        self.worker.reports(&self.bench.gateway, report);
    }

    async fn hears(&mut self) -> BuildStatus {
        loop {
            let order = meh_testing::soon(self.worker.orders.recv()).await.unwrap();
            if let GatewayRequest::Checked(checked) = order.what {
                return *checked.is;
            }
        }
    }
}

#[tokio::test]
async fn a_device_hears_how_the_builds_went_that_its_threads_wait_for() {
    let mut its = Watching::begins().await;
    let runs = "/repos/acme/api/actions/runs/7";
    its.github.set(|seen| {
        let passed = json!([
            check("lint", Some("SUCCESS")),
            check("old", Some("CANCELLED"))
        ]);
        seen.commits.insert("a".repeat(40), passed);
        let runs_on = json!([check("lint", Some("SUCCESS")), check("test", None)]);
        seen.commits.insert("b".repeat(40), runs_on);
        let ended = json!({"name": "Release", "status": "completed", "conclusion": "failure"});
        seen.rest.insert(runs.to_owned(), ended);
        let job = |name: &str, how: &str| json!({"name": name, "conclusion": how});
        let jobs = json!({"jobs": [job("test", "success"), job("build", "failure")]});
        seen.rest.insert(format!("{runs}/jobs"), jobs);
    });
    let gone = commit('c');
    its.waits_for(&[commit('a'), commit('b'), gone.clone(), run("acme/api")]);
    let mut heard = [its.hears().await, its.hears().await, its.hears().await];
    heard.sort_by_key(|built| built.of.clone());
    let says = heard.each_ref().map(BuildStatus::says);
    assert_eq!(
        says,
        [
            "aaaaaaa was canceled: old.",
            "GitHub can't find ccccccc.",
            "Release failed: build.",
        ],
        "and nothing of the one that still runs"
    );
}

#[tokio::test]
async fn a_device_hears_that_a_run_waits_for_an_approval_and_asks_no_more_than_it_has_to() {
    let mut its = Watching::begins().await;
    let release = "/repos/acme/api/actions/runs/7";
    let of = |run: u64| {
        let run = format!("https://github.com/acme/api/actions/runs/{run}");
        WatchTarget::of_url(&run).unwrap()
    };
    its.github.set(|seen| {
        let is = |title: &str, status: &str, conclusion: Option<&str>| {
            let name = title.split(' ').next();
            json!({
                "name": name, "display_title": title, "run_attempt": 2,
                "status": status, "conclusion": conclusion,
            })
        };
        let runs = [
            is("Release v0.3.0", "waiting", None),
            is("Timer", "waiting", None),
            is("Fork", "completed", Some("action_required")),
            is("Test", "in_progress", None),
            is("Unseen", "waiting", None),
        ];
        for (at, run) in (7..).zip(runs) {
            let path = format!("/repos/acme/api/actions/runs/{at}");
            seen.rest.insert(path, run);
        }
        let waits = |name: &str, reviewers: Value| {
            json!({"environment": {"name": name}, "wait_timer": 30, "reviewers": reviewers})
        };
        let jo = json!([{"type": "User", "reviewer": {"login": "jo"}}]);
        let both = json!([waits("release", jo), waits("later", json!([]))]);
        let pending = format!("{release}/pending_deployments");
        seen.rest.insert(pending, both);
        let timer = "/repos/acme/api/actions/runs/8/pending_deployments";
        let timer_only = json!([waits("later", json!([]))]);
        seen.rest.insert(timer.to_owned(), timer_only);
    });
    its.waits_for(&[of(7), of(8), of(9), of(10), of(11)]);
    let mut heard = vec![];
    for _ in 7..=11 {
        heard.push(its.hears().await);
    }
    heard.sort_by_key(|built| built.of.clone());
    let says: Vec<_> = heard.iter().map(BuildStatus::says).collect();
    assert_eq!(
        says,
        [
            "Release v0.3.0 is waiting for approval: release.",
            "Timer is still running.",
            "Fork is waiting for approval.",
            "Test is still running.",
            "Unseen is waiting for approval.",
        ]
    );
    assert!(heard.iter().all(|built| built.attempt == 2));
    assert_eq!(its.github.times("pending_deployments"), 3);
    assert_eq!(its.github.times("/jobs"), 0);
}

#[tokio::test]
async fn once_github_allows_no_more_it_rests_until_it_does() {
    let its = Watching::begins().await;
    its.github.set(|seen| seen.points_left = Some(0));
    its.waits_for(&[commit('c')]);
    let gateway = &its.bench.gateway;
    let pace = async || gateway.with(|core| core.view().github().pace());
    meh_testing::until(pace, |pace| *pace == Pace::Stopped).await;
    let is_due = async || {
        gateway.with(|core| {
            let mut view = core.view();
            view.mine_mut::<State>().builds.looked_ms = now_ms() - HOUR;
            plan(&mut view);
            view.work(|work| work.now_if_due(&key(), now_ms()).is_some())
        })
    };
    meh_testing::until(is_due, |is_due| !is_due).await;
}

#[tokio::test]
async fn builds_that_are_too_much_for_github_are_asked_about_in_parts() {
    let mut its = Watching::begins().await;
    its.github.set(|seen| seen.most_at_once = Some(1));
    its.waits_for(&[commit('a'), commit('b'), commit('c')]);
    let mut heard = [its.hears().await, its.hears().await, its.hears().await];
    heard.sort_by_key(|built| built.of.clone());
    assert_eq!(heard.map(|built| built.of), ['a', 'b', 'c'].map(commit));
}

#[tokio::test]
async fn checks_that_cant_all_be_read_arent_taken_for_all_of_them() {
    let its = Watching::begins().await;
    let gateway = &its.bench.gateway;
    let github = gateway.with(|core| core.view().github().clone());
    let (all, pr) = ([commit('a')], [PrId::new("acme/api", 1).unwrap()]);
    for later_pages in [LaterPages::Lost, LaterPages::Endless] {
        its.github.set(|seen| {
            let passed = json!([check("lint", Some("SUCCESS"))]);
            seen.commits.insert("a".repeat(40), passed);
            seen.later_pages = later_pages;
        });
        let built = graphql::built(&github, all.iter()).await.remove(&all[0]);
        let built = built.unwrap().unwrap_err();
        let is_lost = matches!(built, Error::Unreachable(_));
        assert_eq!(is_lost, later_pages == LaterPages::Lost, "{built:?}");
        let read = graphql::read(&github, &pr).await.unwrap();
        assert!(read[&pr[0]].is_err(), "{:?}", read[&pr[0]]);
    }
}

#[tokio::test]
async fn only_the_projects_own_repository_is_looked_at() {
    let mut its = Watching::begins().await;
    its.github.set(|seen| {
        let failed = json!([check("build", Some("FAILURE"))]);
        seen.commits.insert("a".repeat(40), failed);
    });
    its.waits_for(&[run("somebody/else"), commit('a')]);
    let heard = its.hears().await;
    assert_eq!((&heard.of, heard.state()), (&commit('a'), Checks::Failing));
    assert_eq!(its.github.times("somebody"), 0);
}

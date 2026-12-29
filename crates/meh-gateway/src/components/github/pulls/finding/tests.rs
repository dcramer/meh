use super::*;
use crate::{
    bench::{Bench, Worker, summary},
    components::github::tests::{HOUR, Open, Pretend, has_a_project, is_signed_in, with},
};
use meh_link::api::{
    GatewayRequest, Report, WorkerInfo,
    threads::{AlsoPushed, There},
};
use meh_proto::{
    event::{Archived, PrState},
    id::{ProfileId, ProjectId},
    thread::Summary,
};
use serde_json::Value;

const BRANCHES: &str = " b0: ";

fn at(commit: &str, turn: u64) -> Pushed {
    Pushed {
        commit: commit.to_owned(),
        turn,
    }
}

fn thread(number: u64) -> ThreadId {
    static EACH: std::sync::OnceLock<[ThreadId; 3]> = std::sync::OnceLock::new();
    EACH.get_or_init(|| [1, 2, 3].map(ThreadId::made_at))[number as usize - 1]
}

fn without() -> Summary {
    summary(ProfileId::made_at(1))
}

struct Desk {
    github: Pretend,
    bench: Bench,
    worker: Worker,
    project: ProjectId,
}

impl Desk {
    async fn new() -> Self {
        let desk = Self::signed_out().await;
        is_signed_in(&desk.bench, now_ms() + 8 * HOUR);
        desk
    }

    async fn signed_out() -> Self {
        let github = Pretend::starts().await;
        let bench = github.bench();
        let project = has_a_project(&bench);
        let worker = Worker::joins(&bench.gateway, 2);
        Self {
            github,
            bench,
            worker,
            project,
        }
    }

    fn info() -> WorkerInfo {
        let mut info = WorkerInfo::default();
        info.threads.tells_of_each = true;
        info
    }

    fn there(pushed: &[(ThreadId, &str, Pushed)]) -> BTreeMap<ThreadId, There> {
        let its = pushed.iter().map(|(thread, branch, pushed)| {
            let there = There {
                branch: Some((*branch).to_owned()),
                pushed: Some(pushed.clone()),
                ..There::default()
            };
            (*thread, there)
        });
        its.collect()
    }

    fn has(&self, summary: &Summary, pushed: &[(ThreadId, &str, Pushed)]) {
        self.is_there(summary, Self::there(pushed));
    }

    fn is_there(&self, summary: &Summary, there: BTreeMap<ThreadId, There>) {
        let its = there.keys();
        let its = its.map(|id| (*id, (self.project, summary.clone())));
        let hello = Report::Hello {
            info: Self::info(),
            threads: its.collect(),
            there,
            projects: BTreeMap::new(),
            profiles: Default::default(),
            parts: 0,
        };
        self.worker.reports(&self.bench.gateway, hello);
    }

    fn pushes(&self, pushed: &[(ThreadId, &str, Pushed)]) {
        for (thread, there) in Self::there(pushed) {
            let report = Report::There { thread, there };
            self.worker.reports(&self.bench.gateway, report);
        }
    }

    async fn asks(&self, times: usize) {
        let asked = async || self.github.times(BRANCHES);
        meh_testing::until(asked, |asked| *asked >= times).await;
        let is_over = async || {
            let joins = |core: &mut crate::Core| {
                let mut view = core.view();
                view.work(|work| work.joins(&key())).is_none()
            };
            self.bench.gateway.with(joins)
        };
        meh_testing::until(is_over, |is_over| *is_over).await;
        assert_eq!(self.github.times(BRANCHES), times);
    }

    async fn hears_of(&mut self, thread: ThreadId, id: &str) {
        let is_it = |what: &GatewayRequest| match what {
            GatewayRequest::FoundPr(found) => {
                found.thread == thread && PrId::of_url(&found.pr.is.url).unwrap().to_string() == id
            }
            _ => false,
        };
        let order = self.worker.is_asked(is_it).await;
        self.worker
            .answers(&self.bench.gateway, order, &Value::Null);
    }

    fn hears_nothing(&mut self) {
        let is_one = |what: &GatewayRequest| matches!(what, GatewayRequest::FoundPr(_));
        assert!(self.worker.wasnt_asked(is_one));
    }

    fn long_ago(&self) {
        self.bench.gateway.with(|core| {
            let mut view = core.view();
            let finding = &mut view.mine_mut::<State>().pulls.finding;
            finding.asked.values_mut().for_each(|its| its.at_ms = 1);
            plan(&mut view);
        });
    }

    fn opens_the_panel(&self) {
        self.bench
            .gateway
            .with(|core| note_panel(&mut core.view(), thread(1), PULL_REQUEST_PANEL));
    }
}

#[tokio::test]
async fn it_asks_once_for_each_push_and_each_turn_that_ends() {
    let mut desk = Desk::new().await;
    let one = |pushed| (thread(1), "meh/fix-it", pushed);
    let two = (thread(2), "meh/other", at("b", 1));
    desk.has(&without(), &[one(at("a", 1)), two.clone()]);
    desk.asks(1).await;
    for _ in 0..3 {
        desk.pushes(&[one(at("a", 1)), two.clone()]);
    }
    desk.pushes(&[one(at("a", 9)), two.clone()]);
    desk.asks(2).await;
    desk.hears_nothing();
    desk.github.set(|seen| seen.open = vec![Open::usual(7)]);
    desk.pushes(&[one(at("c", 9)), two.clone()]);
    desk.hears_of(thread(1), "acme/api#7").await;
    desk.asks(3).await;
    let mut nothing_new = Desk::there(&[one(at("d", 12))]);
    nothing_new.get_mut(&thread(1)).unwrap().pushed = None;
    desk.is_there(&with(7, None), nothing_new);
    desk.long_ago();
    desk.asks(3).await;
    desk.hears_nothing();
}

#[tokio::test]
async fn its_the_newest_open_one_from_exactly_that_repository_and_branch() {
    let newest = |number, created| Open {
        created,
        ..Open::usual(number)
    };
    let from_a_fork = Open {
        from: "someone/api",
        ..newest(9, "2026-12-09T00:00:00Z")
    };
    let another = Open {
        branch: "meh/other",
        ..newest(8, "2026-12-08T00:00:00Z")
    };
    let upstream = |created| Open {
        into: "upstream/api",
        ..newest(3, created)
    };
    let of = async |open, is_a_fork: bool| {
        let desk = Desk::new().await;
        let parent = is_a_fork.then_some("upstream/api");
        desk.github
            .set(|seen| (seen.open, seen.parent) = (open, parent));
        desk.has(&without(), &[(thread(1), "meh/fix-it", at("a", 1))]);
        desk
    };
    let several = vec![
        newest(7, "2026-12-07T00:00:00Z"),
        newest(5, "2026-12-05T00:00:00Z"),
        from_a_fork,
        another,
    ];
    of(several, false)
        .await
        .hears_of(thread(1), "acme/api#7")
        .await;
    let both = vec![
        newest(7, "2026-12-07T00:00:00Z"),
        upstream("2026-12-08T00:00:00Z"),
    ];
    of(both, true)
        .await
        .hears_of(thread(1), "upstream/api#3")
        .await;
    let only_a_forks = Open {
        from: "someone/api",
        ..Open::usual(9)
    };
    let mut desk = of(vec![only_a_forks], false).await;
    desk.asks(1).await;
    desk.hears_nothing();
}

#[tokio::test]
async fn one_from_another_branch_is_found_also_while_the_first_is_open() {
    let mut desk = Desk::new().await;
    let second = Open {
        branch: "second",
        ..Open::usual(8)
    };
    desk.github
        .set(|seen| seen.open = vec![Open::usual(7), second]);
    let mut there = Desk::there(&[(thread(1), "meh/fix-it", at("a", 1))]);
    let its = there.get_mut(&thread(1)).unwrap();
    its.pushed = None;
    its.also_pushed = vec![AlsoPushed {
        branch: "second".to_owned(),
        is: at("b", 1),
    }];
    desk.is_there(&with(7, None), there);
    desk.hears_of(thread(1), "acme/api#8").await;
    desk.asks(1).await;
}

#[tokio::test]
async fn one_that_was_merged_meanwhile_isnt_open() {
    let mut desk = Desk::new().await;
    desk.github
        .set(|seen| (seen.open, seen.is_merged_meanwhile) = (vec![Open::usual(7)], true));
    desk.has(&without(), &[(thread(1), "meh/fix-it", at("a", 1))]);
    desk.asks(1).await;
    desk.hears_nothing();
}

#[tokio::test]
async fn one_thats_over_doesnt_hide_the_next_one() {
    let mut desk = Desk::new().await;
    desk.github.set(|seen| seen.open = vec![Open::usual(7)]);
    let mut merged = with(6, None);
    merged.pr.as_mut().unwrap().state = PrState::Merged;
    desk.has(&merged, &[(thread(1), "meh/fix-it", at("a", 1))]);
    desk.hears_of(thread(1), "acme/api#7").await;
}

#[tokio::test]
async fn it_isnt_asked_for_a_device_that_may_not_know_or_a_thread_put_away() {
    let mut desk = Desk::new().await;
    desk.github.set(|seen| seen.open = vec![Open::usual(7)]);
    let mut archived = without();
    archived.archived = Some(Archived::ByHand);
    let its = [(thread(1), "meh/fix-it", at("a", 1))];
    desk.has(&archived, &its);
    let project = desk.project;
    let in_group = |group: Option<&str>| {
        let group = group.map(str::to_owned);
        move |state: &mut meh_link::shared::State| {
            let its = state.projects.get_mut(&project).unwrap();
            its.group = group;
        }
    };
    let works = |state: &mut meh_link::shared::State| {
        state.devices.get_mut(&desk.worker.id).unwrap().group = Some("Work".into());
    };
    desk.bench.edits(works).unwrap();
    desk.bench.edits(in_group(Some("Home"))).unwrap();
    desk.has(&without(), &its);
    let mut says = Desk::info();
    let remote = "https://github.com/acme/api".to_owned();
    says.projects.remotes = [(project, remote)].into();
    desk.worker
        .reports(&desk.bench.gateway, Report::Info { info: says });
    desk.asks(0).await;
    desk.bench.edits(in_group(Some("Work"))).unwrap();
    desk.has(&without(), &its);
    desk.hears_of(thread(1), "acme/api#7").await;
}

#[tokio::test]
async fn whats_missed_while_nobody_is_signed_in_or_github_is_away_is_found_later() {
    let mut desk = Desk::signed_out().await;
    let its = [(thread(1), "meh/fix-it", at("a", 1))];
    desk.has(&without(), &its);
    desk.asks(0).await;
    desk.github
        .set(|seen| (seen.open, seen.why) = (vec![Open::usual(7)], Some("it broke")));
    is_signed_in(&desk.bench, now_ms() + 8 * HOUR);
    desk.asks(1).await;
    for _ in 0..3 {
        desk.pushes(&its);
    }
    desk.asks(1).await;
    desk.github.set(|seen| seen.why = None);
    desk.long_ago();
    desk.hears_of(thread(1), "acme/api#7").await;
    desk.asks(2).await;
}

#[tokio::test]
async fn a_device_that_went_before_it_heard_hears_when_its_back() {
    let mut desk = Desk::new().await;
    desk.github.set(|seen| seen.open = vec![Open::usual(7)]);
    let its = [(thread(1), "meh/fix-it", at("a", 1))];
    desk.has(&without(), &its);
    let is_told = |what: &GatewayRequest| matches!(what, GatewayRequest::FoundPr(_));
    desk.worker.is_asked(is_told).await;
    desk.bench.gateway.unlink(desk.worker.id, desk.worker.link);
    desk.asks(1).await;
    desk.long_ago();
    desk.asks(1).await;
    desk.worker.comes_back(&desk.bench.gateway);
    desk.has(&without(), &its);
    desk.hears_of(thread(1), "acme/api#7").await;
}

#[tokio::test]
async fn opening_the_panel_asks_again() {
    let mut desk = Desk::new().await;
    desk.has(&without(), &[(thread(1), "meh/fix-it", at("a", 1))]);
    desk.asks(1).await;
    desk.github.set(|seen| seen.open = vec![Open::usual(7)]);
    desk.long_ago();
    desk.asks(1).await;
    desk.opens_the_panel();
    desk.hears_of(thread(1), "acme/api#7").await;
}

#[test]
fn a_panel_thats_open_and_a_github_thats_away_arent_asked_about_all_the_time() {
    const SECOND: u64 = 1_000;
    let sought = Sought {
        worker: DeviceId::made_at(1),
        branch: Branch {
            repository: "acme/api".into(),
            name: "meh/fix-it".into(),
        },
        pushed: at("a", 1),
    };
    let from = (thread(1), "meh/fix-it".to_owned());
    let all: All = [(from.clone(), sought.clone())].into();
    let mut finding = Finding::default();
    let due = |finding: &Finding, now| finding.due_ms(&from, &sought, now);
    assert_eq!(due(&finding, 0), Some(0));
    let mut now = 1_000 * SECOND;
    for minutes in [1, 2, 4, 8, 16, 32, 60, 60] {
        assert_eq!(finding.begins(all.clone(), now).len(), 1);
        assert!(finding.begins(all.clone(), now).is_empty());
        let next = now + minutes * 60 * SECOND;
        assert_eq!(due(&finding, now), Some(next));
        now = next;
    }
    finding.opened.insert(thread(1));
    finding.begins(all.clone(), now);
    finding.is_answered(&from, &sought);
    assert_eq!(due(&finding, now), None, "opening it was answered too");
    finding.opened.insert(thread(1));
    assert_eq!(due(&finding, now), Some(now + 30 * SECOND));
    assert_eq!(due(&finding, now - 1), Some(0), "the clock went back");
    let who = "robin".to_owned();
    finding.keeps_only(&all, Some(&who));
    assert_eq!(due(&finding, now), Some(0), "somebody else may see it");
}

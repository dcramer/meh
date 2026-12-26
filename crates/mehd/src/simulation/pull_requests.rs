use super::{FakeGitHub, LOCAL_DEVICE, MAY_REPEAT, Simulation, has_settled, turn_ends};
use crate::{git, now_ms, tools::Tools};
use meh_link::shared::State;
use meh_proto::{
    content::Block,
    event::{Archived, Awaited, EventKind, PrState, TurnEnd, Wait},
    id::{ThreadId, WaitId},
    pr::{Check, CheckState, MergeMethod, Mergeable, Merging, PrDetail, Review, Verdict},
};
use serde_json::json;
use std::collections::BTreeMap;

const MAY_HAVE_HAD_IT: &str = "You may already have had what comes with this.";
const CUT_OFF: &str = "meh restarted while you were working";
const APPROVED: &str = "maria approved #482.";
const FAILED: &str = "Checks failed on #482: test.";
const PASSED: &str = "The check passed on #482.";
const MERGED: &str = "#482 was merged.";
const CONFLICTS: &str = "#482 has conflicts with its base branch.";
const STILL_FAIL: &str = "Checks still fail on #482: test.";

pub(crate) fn sample_open_pr() -> PrDetail {
    PrDetail {
        node: String::new(),
        number: 482,
        url: "https://github.com/acme/api/pull/482".into(),
        title: "Fix it".into(),
        branch: "meh/fix-it".into(),
        state: PrState::Open,
        checks: vec![],
        reviews: vec![],
        comments: vec![],
        mergeable: Mergeable::Yes,
        changes_requested: false,
        size: None,
        yours: true,
        head: "a".repeat(40),
        merges_by: MergeMethod::Merge,
        from: "acme/api".into(),
        merging: Merging::default(),
    }
}

fn approved(pr: PrDetail) -> PrDetail {
    let review = Review {
        id: "1".into(),
        author: "maria".into(),
        verdict: Verdict::Approved,
        body: String::new(),
    };
    PrDetail {
        reviews: vec![review],
        ..pr
    }
}

pub(super) fn failed(pr: PrDetail) -> PrDetail {
    checked(CheckState::Failed, pr)
}

pub(super) fn passed(pr: PrDetail) -> PrDetail {
    checked(CheckState::Passed, pr)
}

fn checked(state: CheckState, pr: PrDetail) -> PrDetail {
    let check = Check {
        name: "test".into(),
        state,
        url: None,
        took_ms: None,
        was_cancelled: false,
    };
    PrDetail {
        checks: vec![check],
        ..pr
    }
}

struct Watched {
    simulation: Simulation,
    thread: ThreadId,
    first_checkpoint: usize,
}

impl Watched {
    async fn new() -> Self {
        Self::with_auto_fix(true).await
    }

    async fn with_auto_fix(is_on: bool) -> Self {
        let mut simulation = Simulation::not_started(1);
        simulation.fixes_itself = is_on;
        simulation.github = FakeGitHub::has(sample_open_pr());
        simulation.start(&simulation.folder.clone(), true);
        let thread = simulation.thread(LOCAL_DEVICE, "One", None).await;
        simulation.ends(LOCAL_DEVICE, thread, "One").await;
        let its = Self {
            simulation,
            thread,
            first_checkpoint: 0,
        };
        its.hears(&sample_open_pr()).await;
        let first_checkpoint = its.simulation.checkpoints.lock().unwrap().len() - 1;
        Self {
            first_checkpoint,
            ..its
        }
    }

    async fn hears(&self, pr: &PrDetail) {
        let outpost = &self.simulation.devices[LOCAL_DEVICE];
        self.simulation.github.change(pr);
        let now = self.simulation.github.look().unwrap();
        outpost.take_pr(self.thread, &now).await.unwrap();
    }

    async fn asks_to_wait_for(&self, what: &str) {
        let tools = Tools::new();
        tools.connect(self.simulation.devices[LOCAL_DEVICE].clone());
        let answer = tools.run(self.thread, "wait", json!({"on": [what]}));
        let answer = [Block::text(answer.await.unwrap())];
        self.simulation
            .runtime
            .hears(self.thread, "a-tool", &answer);
    }

    async fn until_told(&self, news: &str) {
        let is_told = || self.delivered().iter().any(|text| text.contains(news));
        self.simulation.until("it should be told", is_told).await;
    }

    fn begins_here(self) -> Self {
        let first_checkpoint = self.simulation.checkpoints.lock().unwrap().len() - 1;
        Self {
            first_checkpoint,
            ..self
        }
    }

    async fn waits(&self, what: Awaited, text: &str, ms: u64) {
        let wait = Wait {
            id: WaitId::made_at(now_ms()),
            what,
            text: text.into(),
            until_ms: now_ms() + ms,
        };
        let worker = self.simulation.devices[LOCAL_DEVICE].worker();
        worker.wait(self.thread, wait).await.unwrap();
    }

    fn delivered(&self) -> Vec<String> {
        self.simulation.runtime.delivered_to(self.thread)
    }

    async fn hears_the_rest(&self) {
        let outpost = &self.simulation.devices[LOCAL_DEVICE];
        let is_known = || {
            let known = outpost.known_prs(self.thread);
            let now = self.simulation.github.now();
            now.iter().all(|pr| known.contains(pr))
        };
        self.simulation
            .until("GitHub's news should come", is_known)
            .await;
        let has_settled = || has_settled(outpost, self.thread);
        self.simulation.until("it should settle", has_settled).await;
        self.simulation.settles().await;
        self.simulation
            .tell(LOCAL_DEVICE, self.thread, "anything else?")
            .await;
        self.simulation.settles().await;
    }

    fn was_told_once(&self, news: &[&str]) {
        let delivered = self.delivered();
        for news in news {
            let mentions = delivered.iter().filter(|text| text.contains(news));
            let (again, first): (Vec<_>, Vec<_>) = mentions
                .partition(|text| text.contains(MAY_REPEAT) || text.contains(MAY_HAVE_HAD_IT));
            let times: usize = first.iter().map(|text| text.matches(news).count()).sum();
            assert!(
                times <= 1 && times + again.len() >= 1,
                "{}: \"{news}\" was told {times} times\n{delivered:#?}",
                self.simulation.dir.display()
            );
        }
    }

    fn pushes(&self) -> String {
        let worker = self.simulation.devices[LOCAL_DEVICE].worker();
        let tree = worker.local(self.thread).unwrap().worktree;
        let git = |args: &[&str]| {
            let ran = git::command()
                .arg("-C")
                .arg(tree.folder())
                .args(args)
                .output();
            let ran = ran.unwrap();
            assert!(ran.status.success(), "{ran:?}");
            String::from_utf8(ran.stdout).unwrap().trim().to_owned()
        };
        let who = ["-c", "user.name=a", "-c", "user.email=a@b.c"];
        let commit = ["commit", "--quiet", "--allow-empty", "-m", "more"];
        git(&[&who[..], &commit[..]].concat());
        let branch = format!("refs/remotes/origin/{}", sample_open_pr().branch);
        git(&["update-ref", &branch, "HEAD"]);
        git(&["rev-parse", "HEAD"])
    }

    fn times_logged(&self, wanted: impl Fn(&EventKind) -> bool) -> usize {
        let worker = self.simulation.devices[LOCAL_DEVICE].worker();
        let log = worker.after(self.thread, 0, 1000).unwrap();
        log.iter().filter(|event| wanted(&event.kind)).count()
    }

    async fn at_every_checkpoint(mut self, check: impl AsyncFn(&Self)) {
        self.simulation.runtime.is_led(false);
        check(&self).await;
        self.simulation.running.shutdown().await;
        self.simulation.devices.clear();
        let checkpoints = std::mem::take(&mut *self.simulation.checkpoints.lock().unwrap());
        assert!(checkpoints.len() > self.first_checkpoint + 2);
        for checkpoint in &checkpoints[self.first_checkpoint..] {
            let its = Self {
                simulation: self.simulation.after(checkpoint),
                thread: self.thread,
                first_checkpoint: 0,
            };
            check(&its).await;
        }
    }
}

#[tokio::test]
async fn news_of_a_pull_request_is_told_once_wherever_mehd_stops() {
    let its = Watched::new().await;
    its.hears(&approved(sample_open_pr())).await;
    its.hears(&failed(approved(sample_open_pr()))).await;
    its.simulation.until_delivered(its.thread, 2).await;
    its.simulation.ends(LOCAL_DEVICE, its.thread, "One").await;
    let last = PrDetail {
        state: PrState::Merged,
        ..failed(approved(sample_open_pr()))
    };
    its.hears(&last).await;
    its.at_every_checkpoint(async |its| {
        its.hears(&last).await;
        its.hears_the_rest().await;
        its.was_told_once(&[APPROVED, MERGED]);
        let times = |news: &str| {
            its.times_logged(
                |kind| matches!(kind, EventKind::PrChanged { note, .. } if note == news),
            )
        };
        assert_eq!([APPROVED, MERGED].map(times), [1, 1]);
        if its.delivered().iter().any(|text| text.contains(FAILED)) {
            its.was_told_once(&[FAILED]);
            assert_eq!(times(FAILED), 1);
        }
    })
    .await;
}

#[tokio::test]
async fn while_auto_fix_is_on_a_failure_starts_one_turn_wherever_mehd_stops() {
    let its = Watched::new().await.begins_here();
    its.hears(&failed(sample_open_pr())).await;
    its.simulation.until_delivered(its.thread, 2).await;
    its.simulation.ends(LOCAL_DEVICE, its.thread, "One").await;
    its.at_every_checkpoint(async |its| {
        its.hears(&failed(sample_open_pr())).await;
        its.hears_the_rest().await;
        its.was_told_once(&[FAILED]);
    })
    .await;
}

#[tokio::test]
async fn while_auto_fix_is_off_a_failure_goes_with_your_next_message_wherever_mehd_stops() {
    let its = Watched::with_auto_fix(false).await.begins_here();
    let turns = its.delivered().len();
    its.hears(&failed(sample_open_pr())).await;
    let says_so = |kind: &EventKind| matches!(kind, EventKind::Unread { because: Some(why), .. } if why == FAILED);
    let is_told = || its.times_logged(says_so) == 1;
    its.simulation.until("you should hear", is_told).await;
    its.simulation.settles().await;
    assert_eq!(its.delivered().len(), turns, "nothing started");
    its.at_every_checkpoint(async |its| {
        its.hears(&failed(sample_open_pr())).await;
        its.hears_the_rest().await;
        its.was_told_once(&[FAILED]);
        assert_eq!(its.times_logged(says_so), 1);
        let ended = its.times_logged(|kind| matches!(kind, EventKind::TurnFinished { .. }));
        let said = its.times_logged(|kind| matches!(kind, EventKind::UserMessage { .. }));
        assert_eq!(ended, said, "only you start one");
    })
    .await;
}

#[tokio::test]
async fn a_fix_that_waits_for_its_turn_never_begins_once_you_turn_auto_fix_off() {
    let its = Watched::new().await;
    let outpost = &its.simulation.devices[LOCAL_DEVICE];
    let worker = outpost.worker();
    let waits = || worker.look_up(|reads| reads.about_to_fix()).unwrap();
    assert!(worker.hold_turns());
    let turns = its.delivered().len();
    its.hears(&failed(sample_open_pr())).await;
    let is_queued = || waits() == [its.thread];
    its.simulation.until("a fix should wait", is_queued).await;
    outpost.set_state(State {
        options_on: BTreeMap::new(),
        ..outpost.state()
    });
    its.simulation
        .until("none should", || waits().is_empty())
        .await;
    worker.let_turns();
    its.simulation.runtime.is_led(false);
    its.simulation.settles().await;
    assert_eq!(its.delivered().len(), turns);
    its.simulation
        .tell(LOCAL_DEVICE, its.thread, "anything else?")
        .await;
    its.simulation.settles().await;
    assert!(its.delivered().last().unwrap().contains(FAILED));
}

#[tokio::test]
async fn a_failure_from_before_a_thread_was_archived_starts_nothing_once_its_back() {
    let mut its = Watched::new().await;
    its.simulation.running.abort_all();
    its.hears(&failed(sample_open_pr())).await;
    let outpost = &its.simulation.devices[LOCAL_DEVICE];
    assert!(!has_settled(outpost, its.thread));
    outpost.archive(its.thread, Archived::ByHand).await.unwrap();
    assert!(has_settled(outpost, its.thread));
}

#[tokio::test]
async fn a_wait_for_a_review_tells_it_once_wherever_mehd_stops() {
    let its = Watched::new().await;
    its.waits(Awaited::Review { pr: None }, "a review of #482", 600_000)
        .await;
    let last = PrDetail {
        mergeable: Mergeable::Conflicts,
        ..approved(sample_open_pr())
    };
    its.hears(&last).await;
    its.simulation.until_delivered(its.thread, 2).await;
    its.simulation.ends(LOCAL_DEVICE, its.thread, "One").await;
    its.at_every_checkpoint(async |its| {
        its.hears(&last).await;
        its.hears_the_rest().await;
        its.was_told_once(&[APPROVED, CONFLICTS]);
    })
    .await;
}

#[tokio::test]
async fn a_wait_for_checks_tells_them_once_wherever_mehd_stops() {
    let its = Watched::new().await;
    its.waits(Awaited::Checks { pr: None }, "checks on #482", 600_000)
        .await;
    let last = failed(approved(sample_open_pr()));
    its.hears(&last).await;
    its.simulation.until_delivered(its.thread, 2).await;
    its.simulation.ends(LOCAL_DEVICE, its.thread, "One").await;
    its.at_every_checkpoint(async |its| {
        its.hears(&last).await;
        its.hears_the_rest().await;
        its.was_told_once(&[APPROVED, FAILED]);
    })
    .await;
}

#[tokio::test]
async fn news_ends_its_wait_at_once_so_cancelling_it_loses_nothing() {
    for (what, text) in [
        (Awaited::Checks { pr: None }, "checks on #482"),
        (Awaited::Review { pr: None }, "a review of #482"),
    ] {
        let mut its = Watched::new().await;
        its.simulation.running.abort_all();
        its.waits(what, text, 600_000).await;
        let worker = its.simulation.devices[LOCAL_DEVICE].worker();
        let wait = worker.summary(its.thread).unwrap().waits[0].id;
        its.hears(&passed(approved(sample_open_pr()))).await;
        worker.cancel_wait(its.thread, wait).await.unwrap();
        its.simulation.until_delivered(its.thread, 2).await;
        its.simulation.ends(LOCAL_DEVICE, its.thread, "One").await;
        its.was_told_once(&[APPROVED, PASSED]);
    }
}

#[tokio::test]
async fn news_goes_on_after_the_repository_is_renamed() {
    let its = Watched::new().await;
    let named = |url: &str| PrDetail {
        node: "N1".into(),
        url: url.into(),
        ..sample_open_pr()
    };
    its.hears(&named("https://github.com/acme/api/pull/482"))
        .await;
    let renamed = named("https://github.com/acme/backend/pull/482");
    its.hears(&failed(approved(renamed))).await;
    its.simulation.until_delivered(its.thread, 2).await;
    its.was_told_once(&[APPROVED, FAILED]);
}

#[tokio::test]
async fn a_wait_for_some_time_ends_once_wherever_mehd_stops() {
    let its = Watched::new().await;
    its.waits(Awaited::Time, "a minute", 5).await;
    its.simulation.until_delivered(its.thread, 2).await;
    its.simulation.ends(LOCAL_DEVICE, its.thread, "One").await;
    its.at_every_checkpoint(async |its| {
        if its.times_logged(|kind| matches!(kind, EventKind::Waiting(_))) == 0 {
            return;
        }
        its.hears_the_rest().await;
        its.was_told_once(&["A minute passed."]);
    })
    .await;
}

#[tokio::test]
async fn failed_checks_never_start_a_stopped_thread_wherever_mehd_stops() {
    let its = Watched::new().await;
    its.simulation.tell(LOCAL_DEVICE, its.thread, "go on").await;
    its.waits(Awaited::Review { pr: None }, "a review of #482", 600_000)
        .await;
    let worker = its.simulation.devices[LOCAL_DEVICE].worker();
    worker.stop_turn(its.thread).await.unwrap();
    its.simulation.until_idle(LOCAL_DEVICE, its.thread).await;
    let from = its.simulation.checkpoints.lock().unwrap().len() - 1;
    let its = Watched {
        first_checkpoint: from,
        ..its
    };
    let last = failed(approved(sample_open_pr()));
    its.hears(&last).await;
    its.at_every_checkpoint(async |its| {
        its.hears(&last).await;
        let waits = || {
            let worker = its.simulation.devices[LOCAL_DEVICE].worker();
            !worker.summary(its.thread).unwrap().waits.is_empty()
        };
        its.simulation
            .until("the wait should end", || !waits())
            .await;
        let delivered = its.delivered();
        let place = its.simulation.dir.display();
        let said = its.times_logged(|kind| matches!(kind, EventKind::UserMessage { .. }));
        let starts = delivered
            .iter()
            .filter(|text| !text.contains(CUT_OFF))
            .count();
        assert!(starts <= said, "it waits for you, {place}: {delivered:#?}");
        its.hears_the_rest().await;
        its.was_told_once(&[APPROVED, FAILED]);
    })
    .await;
}

fn says_they_still_fail(kind: &EventKind) -> bool {
    matches!(kind, EventKind::Unread { because: Some(why), .. } if why == STILL_FAIL)
}

#[tokio::test]
async fn you_hear_once_that_checks_still_fail_wherever_mehd_stops() {
    let its = Watched::new().await;
    its.hears(&failed(sample_open_pr())).await;
    its.simulation.until_delivered(its.thread, 2).await;
    let its = its.begins_here();
    its.simulation.ends(LOCAL_DEVICE, its.thread, "One").await;
    let is_told = || its.times_logged(says_they_still_fail) == 1;
    its.simulation.until("you should hear", is_told).await;
    its.simulation
        .runtime
        .say(its.thread, EventKind::note("Later."));
    its.simulation
        .runtime
        .say(its.thread, turn_ends(TurnEnd::Finished));
    its.at_every_checkpoint(async |its| {
        let is_told = || its.times_logged(says_they_still_fail) > 0;
        its.simulation.until("you should hear", is_told).await;
        its.simulation.settles().await;
        assert_eq!(its.times_logged(says_they_still_fail), 1);
    })
    .await;
}

#[tokio::test]
async fn you_hear_that_checks_still_fail_once_for_each_commit() {
    let its = Watched::new().await;
    its.simulation.runtime.is_led(false);
    let at = |commit: &str| PrDetail {
        head: commit.repeat(40),
        ..sample_open_pr()
    };
    for (turns, commit, times) in [(2, "a", 1), (2, "a", 1), (3, "b", 2)] {
        its.hears(&at(commit)).await;
        its.hears(&failed(at(commit))).await;
        its.simulation.until_delivered(its.thread, turns).await;
        its.simulation.settles().await;
        let is_told = || its.times_logged(says_they_still_fail) >= times;
        its.simulation.until("you should hear", is_told).await;
    }
    assert_eq!(its.times_logged(says_they_still_fail), 2);
}

#[tokio::test]
async fn a_failure_is_told_once_however_a_wait_for_checks_finds_it() {
    let now = failed(sample_open_pr());
    for (is_heard_before, already_waits) in [(false, false), (true, false), (false, true)] {
        let its = Watched::new().await;
        its.simulation.tell(LOCAL_DEVICE, its.thread, "go on").await;
        if already_waits {
            its.asks_to_wait_for("checks").await;
        }
        let its = its.begins_here();
        its.simulation.github.change(&now);
        if is_heard_before {
            its.hears(&now).await;
        }
        its.asks_to_wait_for("checks").await;
        its.simulation.ends(LOCAL_DEVICE, its.thread, "One").await;
        its.until_told(FAILED).await;
        its.simulation.runtime.is_led(false);
        its.simulation
            .runtime
            .say(its.thread, turn_ends(TurnEnd::Finished));
        its.at_every_checkpoint(async |its| {
            its.hears_the_rest().await;
            its.was_told_once(&[FAILED]);
        })
        .await;
    }
}

#[tokio::test]
async fn a_failure_that_ended_a_wait_isnt_told_again_by_the_next_one() {
    let its = Watched::new().await;
    its.simulation.tell(LOCAL_DEVICE, its.thread, "go on").await;
    its.asks_to_wait_for("checks").await;
    its.hears(&failed(sample_open_pr())).await;
    let ends = || its.times_logged(|kind| matches!(kind, EventKind::WaitOver { .. }));
    its.simulation
        .until("the wait should end", || ends() == 1)
        .await;
    its.asks_to_wait_for("checks").await;
    let is_over = || ends() == 2;
    its.simulation
        .until("the next one should end too", is_over)
        .await;
    let its = its.begins_here();
    its.simulation.ends(LOCAL_DEVICE, its.thread, "One").await;
    its.until_told(FAILED).await;
    its.simulation.runtime.is_led(false);
    its.simulation
        .runtime
        .say(its.thread, turn_ends(TurnEnd::Finished));
    its.at_every_checkpoint(async |its| {
        its.hears_the_rest().await;
        its.was_told_once(&[FAILED]);
    })
    .await;
}

#[tokio::test]
async fn checks_from_before_a_push_never_end_a_wait_for_those_after_it() {
    for (has_passed_unheard, finds_it_when_it_looks) in
        [(false, true), (false, false), (true, true), (true, false)]
    {
        let its = Watched::new().await;
        its.simulation.tell(LOCAL_DEVICE, its.thread, "go on").await;
        let at = |head: &str| PrDetail {
            head: head.to_owned(),
            ..sample_open_pr()
        };
        let before = at(&its.pushes());
        if has_passed_unheard {
            its.hears(&passed(before.clone())).await;
        }
        let before = failed(before);
        let after = at(&its.pushes());
        if finds_it_when_it_looks {
            its.simulation.github.change(&before);
        }
        let looks = its.simulation.github.looks();
        its.asks_to_wait_for("checks").await;
        its.simulation.ends(LOCAL_DEVICE, its.thread, "One").await;
        let has_looked = || its.simulation.github.looks() > looks;
        its.simulation.until("meh should look", has_looked).await;
        its.hears(&before).await;
        let worker = its.simulation.devices[LOCAL_DEVICE].worker();
        assert_eq!(worker.summary(its.thread).unwrap().waits.len(), 1);
        its.hears(&passed(after)).await;
        its.until_told(PASSED).await;
        let delivered = its.delivered();
        assert!(
            !delivered.iter().any(|text| text.contains(FAILED)),
            "{delivered:#?}"
        );
    }
}

#[tokio::test]
async fn a_review_that_nobody_told_the_agent_ends_a_wait_for_one() {
    let its = Watched::new().await;
    its.simulation.tell(LOCAL_DEVICE, its.thread, "go on").await;
    let its = its.begins_here();
    its.hears(&approved(sample_open_pr())).await;
    its.asks_to_wait_for("review").await;
    its.simulation.ends(LOCAL_DEVICE, its.thread, "One").await;
    its.until_told(APPROVED).await;
    its.simulation.ends(LOCAL_DEVICE, its.thread, "One").await;
    its.at_every_checkpoint(async |its| {
        its.simulation.settles().await;
        let waits = its.times_logged(|kind| matches!(kind, EventKind::Waiting(_)));
        if waits > 0 {
            its.until_told(APPROVED).await;
        }
        its.hears_the_rest().await;
        its.was_told_once(&[APPROVED]);
    })
    .await;
}

#[tokio::test]
async fn a_merge_that_ends_two_waits_is_told_once() {
    let its = Watched::new().await;
    its.simulation.tell(LOCAL_DEVICE, its.thread, "go on").await;
    for what in ["checks", "review"] {
        its.asks_to_wait_for(what).await;
    }
    its.simulation.ends(LOCAL_DEVICE, its.thread, "One").await;
    let its = its.begins_here();
    let merged = PrDetail {
        state: PrState::Merged,
        ..sample_open_pr()
    };
    its.hears(&merged).await;
    its.until_told(MERGED).await;
    its.simulation.ends(LOCAL_DEVICE, its.thread, "One").await;
    its.at_every_checkpoint(async |its| {
        its.hears_the_rest().await;
        its.was_told_once(&[MERGED]);
        let worker = its.simulation.devices[LOCAL_DEVICE].worker();
        assert_eq!(worker.summary(its.thread).unwrap().waits, []);
    })
    .await;
}

#[tokio::test]
async fn any_link_to_its_own_pull_request_waits_for_its_checks() {
    let its = Watched::new().await;
    its.simulation.tell(LOCAL_DEVICE, its.thread, "go on").await;
    for rest in ["", "/files", "/checks?check_run_id=1", "#issuecomment-1"] {
        let link = format!("https://github.com/acme/api/pull/482{rest}");
        its.asks_to_wait_for(&link).await;
        let worker = its.simulation.devices[LOCAL_DEVICE].worker();
        let waits = worker.summary(its.thread).unwrap().waits;
        let whats: Vec<_> = waits.into_iter().map(|wait| wait.what).collect();
        assert_eq!(
            whats,
            [Awaited::Checks {
                pr: sample_open_pr().id()
            }],
            "{link}"
        );
    }
}

#[tokio::test]
async fn a_pull_request_that_is_over_is_not_waited_for() {
    let merged = PrDetail {
        state: PrState::Merged,
        ..sample_open_pr()
    };
    for what in ["checks", "review"] {
        let its = Watched::new().await;
        its.hears(&merged).await;
        its.simulation.tell(LOCAL_DEVICE, its.thread, "go on").await;
        its.asks_to_wait_for(what).await;
        its.simulation.runtime.is_led(false);
        its.simulation.runtime.finish(its.thread, "One");
        its.simulation.settles().await;
        let worker = its.simulation.devices[LOCAL_DEVICE].worker();
        assert_eq!(worker.summary(its.thread).unwrap().waits, [], "{what}");
    }
}

#[tokio::test]
async fn the_gateways_message_arrives_after_the_repository_is_renamed() {
    let its = Watched::new().await;
    let named = |url: &str| PrDetail {
        node: "N1".into(),
        url: url.into(),
        ..sample_open_pr()
    };
    its.hears(&named("https://github.com/acme/api/pull/482"))
        .await;
    let renamed = named("https://github.com/acme/backend/pull/482");
    its.simulation.github.change(&failed(renamed));
    let outpost = &its.simulation.devices[LOCAL_DEVICE];
    let news = its.simulation.github.told(482, BTreeMap::new()).unwrap();
    outpost.take_prs(&[news]).await.unwrap();
    its.until_told(FAILED).await;
}

#[tokio::test]
async fn you_dont_hear_that_checks_still_fail_on_a_thread_you_stopped() {
    let its = Watched::new().await;
    its.hears(&failed(sample_open_pr())).await;
    its.simulation.until_delivered(its.thread, 2).await;
    let worker = its.simulation.devices[LOCAL_DEVICE].worker();
    worker.stop_turn(its.thread).await.unwrap();
    its.simulation.settles().await;
    assert!(!worker.summary(its.thread).unwrap().now().is_running());
    assert_eq!(its.times_logged(says_they_still_fail), 0);
}

fn second() -> PrDetail {
    PrDetail {
        number: 483,
        url: "https://github.com/acme/api/pull/483".into(),
        branch: "second".into(),
        ..sample_open_pr()
    }
}

#[tokio::test]
async fn another_one_is_found_beside_an_open_one_and_the_same_isnt_news() {
    let its = Watched::new().await;
    let changes = || its.times_logged(|kind| matches!(kind, EventKind::PrChanged { .. }));
    its.hears(&sample_open_pr()).await;
    assert_eq!(changes(), 1, "pr_open said so already");
    its.hears(&second()).await;
    its.hears(&second()).await;
    assert_eq!(changes(), 2);
    let worker = its.simulation.devices[LOCAL_DEVICE].worker();
    let numbers = || -> Vec<_> {
        let summary = worker.summary(its.thread).unwrap();
        summary.pull_requests().map(|pr| pr.number).collect()
    };
    assert_eq!(numbers(), [483, 482]);
    let merged = PrDetail {
        state: PrState::Merged,
        ..second()
    };
    its.hears(&merged).await;
    assert_eq!(numbers(), [482, 483], "the open one leads");
}

#[tokio::test]
async fn several_that_fail_at_once_are_one_message_wherever_mehd_stops() {
    const ITS_CHECKS: &str = "Checks failed on #483: test.";
    let its = Watched::new().await;
    its.hears(&second()).await;
    its.simulation.runtime.is_led(false);
    let its = its.begins_here();
    let turns = its.delivered().len();
    for pr in [failed(sample_open_pr()), failed(second())] {
        its.simulation.github.change(&pr);
    }
    let both = || [482, 483].map(|at| its.simulation.github.told(at, BTreeMap::new()).unwrap());
    its.simulation.devices[LOCAL_DEVICE]
        .take_prs(&both())
        .await
        .unwrap();
    its.simulation.until_delivered(its.thread, turns + 1).await;
    let delivered = its.delivered();
    let last = delivered.last().unwrap();
    assert!(last.contains(FAILED) && last.contains(ITS_CHECKS), "{last}");
    its.at_every_checkpoint(async |its| {
        its.hears_the_rest().await;
        its.was_told_once(&[FAILED, ITS_CHECKS]);
    })
    .await;
}

#[tokio::test]
async fn a_link_to_one_of_several_waits_for_that_one() {
    let its = Watched::new().await;
    its.hears(&second()).await;
    its.simulation.tell(LOCAL_DEVICE, its.thread, "go on").await;
    its.asks_to_wait_for("https://github.com/acme/api/pull/482")
        .await;
    let worker = its.simulation.devices[LOCAL_DEVICE].worker();
    let waits = || worker.summary(its.thread).unwrap().waits;
    let of_the_first = Awaited::Checks {
        pr: sample_open_pr().id(),
    };
    assert_eq!(waits()[0].what, of_the_first);
    its.hears(&passed(second())).await;
    assert_eq!(waits().len(), 1, "that's the other one");
    its.hears(&passed(sample_open_pr())).await;
    assert_eq!(waits(), []);
}

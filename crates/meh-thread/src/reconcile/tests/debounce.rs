use super::*;
use meh_proto::event::Archived;
use meh_proto::pr::{FIND_OUT_WHY, ONLY_ITS_OWN, RESOLVE};

struct Thread {
    summary: Summary,
    hold: Hold,
    its: Vec<ItsPullRequest>,
    tries: RetryCounts,
    waiting: Vec<(Unheard, bool)>,
    is_on: bool,
}

#[derive(Debug, Default, PartialEq)]
struct Did {
    starts: Vec<String>,
    goes_along: Vec<String>,
    ends_a_wait: Vec<String>,
    asks_you: Option<String>,
}

impl Did {
    fn starts(&self) -> usize {
        self.starts.len()
    }
}

fn names(names: &[&str], state: CheckState) -> Vec<Value> {
    let all = names.iter();
    let all = all.map(|name| json!({"name": name, "state": state, "url": null}));
    all.collect()
}

fn at(head: &str, failed: &[&str], running: &[&str]) -> PrDetail {
    let mut checks = names(failed, CheckState::Failed);
    checks.extend(names(running, CheckState::Running));
    checks.extend(names(&["passed"], CheckState::Passed));
    pr(json!({"head": head, "checks": checks}))
}

fn cancelled(mut pr: PrDetail) -> PrDetail {
    for check in &mut pr.checks {
        check.was_cancelled = check.state == CheckState::Failed;
    }
    pr
}

impl Thread {
    fn new(is_on: bool) -> Self {
        let known = at("a1", &[], &["lint"]);
        let mut summary = summary(json!({}));
        summary.pr = Some(known.short());
        Self {
            summary,
            hold: Hold::default(),
            its: vec![its(known)],
            tries: RetryCounts::new(),
            waiting: vec![],
            is_on,
        }
    }

    fn sees(&mut self, minute: u64, pr: &PrDetail) -> Did {
        self.sees_with(minute, pr, None)
    }

    fn sees_with(&mut self, minute: u64, pr: &PrDetail, outdated: Option<&str>) -> Did {
        let at_ms = minute * 60_000;
        let looked = Looked {
            at_ms,
            waits: self.summary.waits.iter().map(|wait| wait.id).collect(),
        };
        let seen = PrSnapshot {
            pr: Box::new(pr.clone()),
            outdated: outdated.map(str::to_owned),
            at_ms: Some(at_ms),
            looked: Some(looked),
        };
        self.reconcile(Some(&ExternalUpdate::PullRequests(vec![seen])), at_ms)
    }

    fn reconcile(&mut self, fact: Option<&ExternalUpdate>, now_ms: u64) -> Did {
        let decided = reconcile(
            ThreadContext {
                thread: thread(99),
                summary: &self.summary,
                hold: &self.hold,
                waits: &self.summary.waits.clone(),
                its: self.its.clone(),
                approvals: &[],
                fixes_itself: self.is_on,
                tries: &self.tries,
                unheard: self.waiting.iter().map(|(item, _)| item.clone()).collect(),
                now_ms,
            },
            fact,
        );
        for its in decided.its {
            self.its.retain(|old| !old.known.is_the_same_as(&its.known));
            self.its.push(its);
        }
        for event in &decided.events {
            if let EventKind::PrChanged { pr, .. } = event {
                let mut all: Vec<_> = self.summary.pull_requests().cloned().collect();
                all.retain(|its| !its.is_the_same_as(pr));
                all.push(pr.clone());
                self.summary.has_pull_requests(all);
            }
        }
        self.tries = decided.tries.unwrap_or_else(|| self.tries.clone());
        let withdraws = &decided.withdraws;
        self.waiting
            .retain(|(item, _)| !withdraws.contains(&item.id));
        for (item, starts) in &mut self.waiting {
            if decided.only_go_along.contains(&item.id) {
                *starts = false;
                let News::ItsPullRequest(news) = &mut item.is else {
                    continue;
                };
                news.iter_mut().for_each(|news| news.is_a_try = false);
            }
        }
        for told in decided.news {
            let is_told = told.news.is_for_the_agent();
            let Some(EventKind::PrChanged { note, .. }) = decided.events.get(told.shown_by) else {
                panic!("{told:?} has no line");
            };
            assert!(!is_told || *note == told.news.news, "{note}");
            let item = Unheard {
                id: format!("pr:{now_ms}:{}", told.shown_by),
                ends_a_wait: false,
                is: News::ItsPullRequest(vec![told.news.clone()]),
            };
            self.waiting.push((item, told.news.is_a_try));
        }
        let over = decided.over.iter();
        for wait in over.clone().flat_map(|over| &over.waits) {
            self.summary.waits.retain(|its| its != wait);
        }
        let mut did = Did {
            ends_a_wait: over.map(|over| over.note.clone()).collect(),
            asks_you: decided.asks_you,
            ..Did::default()
        };
        for (item, starts) in &self.waiting {
            let News::ItsPullRequest(news) = &item.is else {
                continue;
            };
            let words = news.iter().map(PrNews::words);
            match starts {
                true => did.starts.extend(words),
                false => did.goes_along.extend(words),
            }
        }
        did
    }

    fn is_in_a_turn(&mut self, running: bool) {
        let mut now = summary(json!({"running": running}));
        now.pr.clone_from(&self.summary.pr);
        now.waits.clone_from(&self.summary.waits);
        self.summary = now;
    }

    fn hears_all(&mut self) {
        self.waiting.clear();
    }

    fn waits_for_checks(&mut self, until_ms: u64) {
        let wait = Wait {
            until_ms,
            ..wait(CHECKS)
        };
        self.summary.waits.push(wait);
    }
}

fn failed_checks(names: &str) -> String {
    format!("Checks failed on #1: {names}. {ONLY_ITS_OWN}")
}

#[test]
fn all_that_failed_is_told_at_once_when_its_been_quiet_for_3_minutes() {
    let mut its = Thread::new(true);
    assert_eq!(its.sees(1, &at("a1", &["lint"], &["test"])), Did::default());
    assert_eq!(its.sees(3, &at("a1", &["lint"], &["test"])), Did::default());
    let both = at("a1", &["lint", "test"], &[]);
    assert_eq!(its.sees(4, &both), Did::default(), "another failed");
    assert_eq!(its.sees(6, &both), Did::default());
    let did = its.sees(7, &both);
    assert_eq!(did.starts, [failed_checks("lint, test")]);
    assert_eq!(did.asks_you, None, "the agent has it");
    its.hears_all();
    assert_eq!(its.sees(20, &both).starts(), 0, "once");
}

#[test]
fn while_its_off_nothing_starts_and_you_hear_of_it_once() {
    let mut its = Thread::new(false);
    let failed = at("a1", &["lint"], &[]);
    assert_eq!(its.sees(1, &failed), Did::default());
    let did = its.sees(4, &failed);
    assert_eq!(did.goes_along, [failed_checks("lint")]);
    assert_eq!(did.starts(), 0);
    let told = did.asks_you.as_deref();
    assert_eq!(told, Some("Checks failed on #1: lint."));
    assert_eq!(its.sees(9, &failed).asks_you, None);

    let conflicts = conflicting(failed);
    its.sees(10, &conflicts);
    let did = its.sees(13, &conflicts);
    assert!(did.asks_you.unwrap().contains("has conflicts"));
    assert_eq!(did.goes_along.len(), 1, "one report, with all of it");

    its.sees(14, &conflicting(at("a1", &[], &["lint"])));
    its.sees(15, &conflicts);
    assert_eq!(its.sees(18, &conflicts).asks_you, None, "you know of it");

    its.is_on = true;
    its.hears_all();
    assert_eq!(
        its.sees(20, &conflicts),
        Did::default(),
        "that's from before"
    );
    let next = at("b2", &["lint"], &[]);
    its.sees(21, &next);
    assert_eq!(its.sees(24, &next).starts(), 1);
}

#[test]
fn checks_that_never_settle_are_told_after_half_an_hour() {
    let mut its = Thread::new(true);
    for minute in 1..31 {
        let name = format!("run {minute}");
        let changing = at("a1", &["lint"], &[&name]);
        assert_eq!(its.sees(minute, &changing).starts(), 0, "{minute}");
    }
    let did = its.sees(31, &at("a1", &["lint"], &["run"]));
    let told = format!("Checks failed on #1: lint. Others still run. {ONLY_ITS_OWN}");
    assert_eq!(did.starts, [told]);
}

#[test]
fn conflicts_and_a_drop_from_the_queue_say_what_to_do_and_come_again_once_they_were_over() {
    let conflicts = format!("#1 has conflicts with its base branch. {RESOLVE}");
    let out = format!("#1 dropped out of the merge queue: its checks failed there. {FIND_OUT_WHY}");
    for (broken, says) in [(conflicting(passed()), conflicts), (dropped(), out)] {
        let mut its = Thread::new(true);
        for minute in [1, 11] {
            its.sees(minute, &broken);
            assert_eq!(its.sees(minute + 3, &broken).starts, [says.as_str()]);
            its.hears_all();
            assert_eq!(its.sees(minute + 5, &broken).starts(), 0);
            its.sees(minute + 6, &passed());
            its.hears_all();
        }
    }
}

#[test]
fn a_rerun_that_fails_the_same_way_is_no_news_and_another_failure_is() {
    let mut its = Thread::new(true);
    let lint = at("a1", &["lint"], &[]);
    its.sees(1, &lint);
    assert_eq!(its.sees(4, &lint).starts(), 1);
    its.hears_all();
    its.sees(5, &at("a1", &[], &["lint"]));
    let test = at("a1", &["test"], &[]);
    its.sees(6, &test);
    assert_eq!(its.sees(9, &test).starts, [failed_checks("test")]);
    its.hears_all();
    its.sees(10, &lint);
    let did = its.sees(20, &lint);
    assert_eq!((did.starts(), did.goes_along.len()), (0, 0));
    let left = did.asks_you.as_deref();
    assert_eq!(left, Some("Checks still fail on #1: lint."));
}

#[test]
fn a_report_nobody_heard_goes_once_it_isnt_so_and_gives_its_try_back() {
    let lint = at("a1", &["lint"], &[]);
    let waits_with_it = || {
        let mut its = Thread::new(true);
        its.sees(1, &lint);
        assert_eq!(its.sees(4, &lint).starts(), 1);
        assert_eq!(its.tries.values().sum::<u32>(), 1);
        its
    };
    for now in [at("a1", &[], &["lint"]), at("b2", &[], &["lint"]), merged()] {
        let mut its = waits_with_it();
        assert_eq!(its.sees(5, &now).starts(), 0, "{now:?}");
        assert_eq!(its.tries.values().sum::<u32>(), 0, "{now:?}");
    }
    let mut its = waits_with_it();
    assert_eq!(
        its.sees_with(5, &lint, Some("a1")).starts(),
        0,
        "it's pushing"
    );

    let mut its = waits_with_it();
    its.sees(5, &at("a1", &[], &["lint"]));
    its.sees(6, &lint);
    assert_eq!(its.sees(9, &lint).starts(), 1, "it never heard the first");
}

#[test]
fn what_it_heard_before_a_report_that_goes_isnt_told_again() {
    let mut its = Thread::new(true);
    let lint = at("a1", &["lint"], &[]);
    its.sees(1, &lint);
    its.sees(4, &lint);
    its.hears_all();
    let both = at("a1", &["lint", "test"], &[]);
    its.sees(5, &both);
    assert_eq!(its.sees(8, &both).starts(), 1);
    its.sees(9, &at("a1", &["lint"], &["test"]));
    assert_eq!(its.sees(20, &lint), Did::default());
}

#[test]
fn it_tries_3_times_whatever_passes_in_between_and_then_its_yours() {
    let mut its = Thread::new(true);
    let mut minute = 1;
    let mut fails = |its: &mut Thread, head: &str| {
        its.sees(minute, &at(head, &[], &[]));
        let failed = at(head, &["lint"], &[]);
        its.sees(minute + 1, &failed);
        its.hears_all();
        let did = its.sees(minute + 4, &failed);
        its.hears_all();
        minute += 10;
        did
    };
    for head in ["b1", "b2", "b3"] {
        assert_eq!(fails(&mut its, head).starts(), 1, "{head}");
    }
    let did = fails(&mut its, "b4");
    assert_eq!((did.starts(), did.goes_along.len()), (0, 1));
    assert_eq!(did.asks_you.as_deref(), Some("Checks failed on #1: lint."));
    assert_eq!(
        what_is_left(&at("b4", &["lint"], &[]), 3),
        "Checks still fail on #1 after 3 tries: lint."
    );
    its.tries.clear();
    assert_eq!(fails(&mut its, "b5").starts(), 1, "you wrote to it");
}

#[test]
fn cancelled_checks_start_nothing_and_tell_nobody_but_who_waits() {
    let stopped = cancelled(at("a1", &["lint"], &[]));
    let mut its = Thread::new(true);
    its.sees(1, &stopped);
    its.hears_all();
    assert_eq!(its.sees(9, &stopped), Did::default());

    let mut its = Thread::new(true);
    its.waits_for_checks(u64::MAX);
    let still_runs = cancelled(at("a1", &["lint"], &["test"]));
    assert_eq!(its.sees(1, &still_runs).ends_a_wait, [""; 0]);
    let ends = its.sees(2, &stopped).ends_a_wait;
    assert_eq!(ends, ["Checks were cancelled on #1: lint."]);
}

#[test]
fn a_wait_ends_with_all_that_failed_and_costs_no_try() {
    let mut its = Thread::new(true);
    its.is_in_a_turn(true);
    its.waits_for_checks(u64::MAX);
    let one = at("a1", &["lint"], &["test"]);
    let both = at("a1", &["lint", "test"], &[]);
    assert_eq!(its.sees(1, &one), Did::default());
    assert_eq!(its.sees(2, &both), Did::default());
    let did = its.sees(5, &both);
    assert_eq!(did.ends_a_wait, ["Checks failed on #1: lint, test."]);
    assert_eq!((did.starts(), its.tries.len()), (0, 0));
    its.is_in_a_turn(false);
    assert_eq!(its.sees(20, &both).starts(), 0, "it knows");
}

#[test]
fn a_wait_for_a_rerun_isnt_ended_by_the_first_that_fails_again() {
    let mut its = Thread::new(true);
    let both = at("a1", &["lint", "test"], &[]);
    its.sees(1, &both);
    its.sees(4, &both);
    its.hears_all();
    its.waits_for_checks(u64::MAX);
    let nothing = [""; 0];
    assert_eq!(
        its.sees(5, &at("a1", &[], &["lint", "test"])).ends_a_wait,
        nothing
    );
    let one = at("a1", &["lint"], &["test"]);
    assert_eq!(its.sees(6, &one).ends_a_wait, nothing);
    assert_eq!(its.sees(7, &both).ends_a_wait, nothing);
    let ends = its.sees(10, &both).ends_a_wait;
    assert_eq!(ends, ["Checks failed on #1: lint, test."]);
}

#[test]
fn a_wait_whose_time_is_up_says_what_failed_so_far() {
    let mut its = Thread::new(true);
    its.waits_for_checks(2 * 60_000);
    let one = at("a1", &["lint"], &["test"]);
    its.sees(1, &one);
    let did = its.reconcile(None, 2 * 60_000);
    let told = "Checks failed on #1: lint. Others still run.";
    assert_eq!(did.ends_a_wait, [told]);
    assert_eq!(its.sees(9, &one).starts(), 0, "it knows");
}

#[test]
fn nothing_is_reported_in_a_turn_or_of_an_archived_thread() {
    let lint = at("a1", &["lint"], &[]);
    let mut its = Thread::new(true);
    its.is_in_a_turn(true);
    its.sees(1, &lint);
    assert_eq!(its.sees(9, &lint), Did::default());
    its.is_in_a_turn(false);
    assert_eq!(its.sees(10, &lint).starts(), 1);

    let mut its = Thread::new(true);
    its.summary.archived = Some(Archived::ByHand);
    its.sees(1, &lint);
    its.summary.archived = None;
    let did = its.sees(90, &lint);
    assert_eq!((did.starts(), did.goes_along.len()), (0, 0));
}

#[test]
fn several_that_fail_are_each_told_and_one_found_broken_is_too() {
    let mut its = Thread::new(true);
    let one = at("a1", &["lint"], &[]);
    let two = second(at("c1", &["test"], &[]));
    for minute in [1, 4] {
        let looked = |pr: &PrDetail| PrSnapshot {
            at_ms: Some(minute * 60_000),
            ..saw(
                pr.clone(),
                Some(Looked {
                    at_ms: minute * 60_000,
                    waits: vec![],
                }),
            )
        };
        let both = ExternalUpdate::PullRequests(vec![looked(&one), looked(&two)]);
        let did = its.reconcile(Some(&both), minute * 60_000);
        assert_eq!(did.starts(), if minute == 1 { 0 } else { 2 });
    }
    assert_eq!(its.tries.values().copied().collect::<Vec<_>>(), [1, 1]);
}

#[test]
fn an_older_look_that_comes_late_and_a_clock_set_back_settle_nothing_early() {
    let lint = at("a1", &["lint"], &[]);
    let mut its = Thread::new(true);
    its.sees(100, &lint);
    assert_eq!(its.sees(99, &lint).starts(), 0);
    assert_eq!(its.sees(102, &lint).starts(), 0, "2 minutes");
    assert_eq!(its.sees(10, &lint).starts(), 0, "another gateway's clock");
    assert_eq!(its.sees(13, &lint).starts(), 1);
}

#[test]
fn what_failed_before_you_turned_it_on_starts_nothing_also_if_its_not_settled() {
    let mut its = Thread::new(false);
    let lint = at("a1", &["lint"], &["test"]);
    its.sees(1, &lint);
    its.is_on = true;
    its.sees(2, &at("a1", &["lint"], &[]));
    let did = its.sees(5, &at("a1", &["lint"], &[]));
    assert_eq!((did.starts(), did.goes_along.len()), (0, 1));
    assert!(did.asks_you.is_some());
    its.sees(6, &at("a1", &["lint", "test"], &[]));
    let did = its.sees(9, &at("a1", &["lint", "test"], &[]));
    assert_eq!(did.starts, [failed_checks("lint, test")], "that's new");
}

#[test]
fn a_fix_that_hasnt_begun_only_goes_along_once_you_turn_it_off() {
    let lint = at("a1", &["lint"], &[]);
    for by_a_look in [false, true] {
        let mut its = Thread::new(true);
        its.sees(1, &lint);
        assert_eq!(its.sees(4, &lint).starts(), 1);
        its.is_on = false;
        let did = match by_a_look {
            true => its.sees(5, &lint),
            false => its.reconcile(Some(&ExternalUpdate::AutoFixIsOff), 5 * 60_000),
        };
        assert_eq!((did.starts(), did.goes_along.len()), (0, 1));
        assert_eq!(its.tries.values().sum::<u32>(), 0);
        let told = did.asks_you.or(its.sees(6, &lint).asks_you);
        assert_eq!(told.as_deref(), Some("Checks still fail on #1: lint."));
        let did = its.sees(9, &lint);
        assert_eq!((did.goes_along.len(), did.asks_you), (1, None));
        its.is_on = true;
        assert_eq!(its.sees(19, &lint).starts(), 0, "that's from before");
    }
}

#[test]
fn a_fix_that_hasnt_begun_waits_for_whatever_else_fails() {
    let mut its = Thread::new(true);
    its.sees(1, &at("a1", &["lint"], &["test"]));
    assert_eq!(its.sees(4, &at("a1", &["lint"], &["test"])).starts(), 1);
    let both = at("a1", &["lint", "test"], &[]);
    assert_eq!(its.sees(5, &both).starts(), 0);
    assert_eq!(its.sees(8, &both).starts, [failed_checks("lint, test")]);
    assert_eq!(its.tries.values().sum::<u32>(), 1);
}

#[test]
fn what_fails_and_passes_again_makes_an_older_failure_no_newer() {
    let mut its = Thread::new(false);
    let lint = at("a1", &["lint"], &[]);
    its.sees(1, &lint);
    its.is_on = true;
    its.sees(2, &at("a1", &["lint", "test"], &[]));
    its.sees(3, &lint);
    let did = its.sees(6, &lint);
    assert_eq!((did.starts(), did.goes_along.len()), (0, 1));
}

#[test]
fn a_wait_for_checks_that_pass_also_says_whats_wrong_besides() {
    let mut its = Thread::new(true);
    its.waits_for_checks(u64::MAX);
    let did = its.sees(1, &conflicting(at("a1", &[], &[])));
    let told = "The check passed on #1. #1 has conflicts with its base branch.";
    assert_eq!(did.ends_a_wait, [told]);
}

#[test]
fn you_hear_of_a_failure_also_while_it_waits_for_something_else() {
    let mut its = Thread::new(false);
    its.summary.waits.push(wait(REVIEW));
    let lint = at("a1", &["lint"], &[]);
    its.sees(1, &lint);
    let did = its.sees(4, &lint);
    assert_eq!(did.asks_you.as_deref(), Some("Checks failed on #1: lint."));
    assert_eq!(its.sees(9, &lint).asks_you, None, "once");
}

#[test]
fn a_look_from_the_panel_that_settles_it_tells_you_too() {
    for is_held in [false, true] {
        let mut its = Thread::new(false);
        if is_held {
            its.hold.set(meh_proto::thread::WaitsForYou::YouStoppedIt);
        }
        let lint = at("a1", &["lint"], &[]);
        its.sees(1, &lint);
        let seen = PrSnapshot {
            at_ms: Some(4 * 60_000),
            ..saw(lint.clone(), None)
        };
        let did = its.reconcile(Some(&ExternalUpdate::PullRequests(vec![seen])), 4 * 60_000);
        let told = did.asks_you.as_deref();
        assert_eq!(told, Some("Checks failed on #1: lint."), "{is_held}");
        assert_eq!(its.sees(9, &lint).asks_you, None);
    }
}

#[test]
fn a_report_stays_with_your_message_until_the_next_one_has_settled() {
    let mut its = Thread::new(false);
    its.sees(1, &at("a1", &["lint"], &["test"]));
    its.sees(4, &at("a1", &["lint"], &["test"]));
    let both = at("a1", &["lint", "test"], &[]);
    let did = its.sees(5, &both);
    assert_eq!(did.goes_along.len(), 1, "it still has the first");
    let did = its.sees(8, &both);
    assert_eq!(did.goes_along, [failed_checks("lint, test")]);
}

#[test]
fn a_failure_from_before_a_push_ends_no_wait_that_came_after_it() {
    let mut its = Thread::new(true);
    let lint = at("a1", &["lint"], &["test"]);
    its.sees(1, &lint);
    its.waits_for_checks(2 * 60_000);
    let seen = PrSnapshot {
        outdated: Some("a1".into()),
        at_ms: None,
        ..saw(lint, None)
    };
    its.reconcile(Some(&ExternalUpdate::PullRequests(vec![seen])), 60_000);
    let did = its.reconcile(None, 2 * 60_000);
    assert!(did.ends_a_wait[0].starts_with("Still nothing"), "{did:?}");
}

#[test]
fn a_second_wait_for_checks_takes_in_an_unheard_settled_failure() {
    let mut its = Thread::new(true);
    let lint = at("a1", &["lint"], &[]);
    its.waits_for_checks(60 * 60_000);
    its.sees(1, &lint);
    let first = its.sees(4, &lint);
    assert_eq!(first.ends_a_wait, ["Checks failed on #1: lint."]);

    its.waiting.push((
        Unheard {
            id: "wait:1".into(),
            ends_a_wait: true,
            is: News::ItsPullRequest(vec![PrNews::result_of(&lint)]),
        },
        true,
    ));
    its.waits_for_checks(60 * 60_000);
    let seen = PrSnapshot {
        pr: Box::new(lint.clone()),
        outdated: None,
        at_ms: None,
        looked: None,
    };
    let decided = reconcile(
        ThreadContext {
            thread: thread(99),
            summary: &its.summary,
            hold: &its.hold,
            waits: &its.summary.waits,
            its: its.its.clone(),
            approvals: &[],
            fixes_itself: its.is_on,
            tries: &its.tries,
            unheard: its.waiting.iter().map(|(item, _)| item.clone()).collect(),
            now_ms: 4 * 60_000,
        },
        Some(&ExternalUpdate::PullRequests(vec![seen])),
    );
    assert_eq!(decided.over.len(), 1, "{decided:?}");
    assert_eq!(decided.over[0].takes_in, ["wait:1"]);
    assert_eq!(decided.over[0].note, "Checks failed on #1: lint.");
}

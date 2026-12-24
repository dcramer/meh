use super::*;
use crate::{FIND_OUT_WHY, News, Other, RESOLVE, Seen as SeenThread};
use meh_proto::{
    event::{PrState, Usage, Wait, WaitEnd},
    id::{ProfileId, QuestionId, ThreadId, WaitId},
    pr::{CheckState, Dropped, Mergeable, PrId},
    thread::WaitsForYou,
    watched::{Ended, Watched},
};
use serde_json::{Value, json};

const BEGAN: u64 = 1_000;
const SOON: u64 = 2_000;
const NO_CHECKS_COME: u64 = BEGAN + 90_000;
const LIMIT: u64 = 3_600_000;
const CHECKS: Awaited = Awaited::Checks { pr: None };
const REVIEW: Awaited = Awaited::Review { pr: None };

fn read<T: serde::de::DeserializeOwned>(mut whole: Value, change: Value) -> T {
    let Value::Object(change) = change else {
        panic!("{change}");
    };
    whole.as_object_mut().unwrap().extend(change);
    serde_json::from_value(whole).unwrap()
}

fn summary(change: Value) -> Summary {
    let whole = json!({
        "seq": 1, "title": "t", "profile": ProfileId::made_at(1),
        "choice": {"model": "m", "effort": null}, "parent": null, "running": false,
        "question": null, "waiting_since_ms": null, "paused_until_ms": null,
        "auto_resume": false, "failed": false, "pr": null, "last_active_ms": 1,
        "usage": Usage::default(),
    });
    read(whole, change)
}

fn pr(change: Value) -> PrDetail {
    let whole = json!({
        "number": 1, "url": "https://github.com/acme/api/pull/1",
        "title": "t", "branch": "b", "state": "open", "checks": [], "reviews": [],
        "comments": [], "mergeable": "yes", "changes_requested": false, "head": "a1",
    });
    read(whole, change)
}

fn checks(states: &[CheckState]) -> PrDetail {
    let each = states.iter().enumerate();
    let each = each.map(|(at, state)| json!({"name": at.to_string(), "state": state, "url": null}));
    pr(json!({ "checks": each.collect::<Vec<_>>() }))
}

fn passed() -> PrDetail {
    checks(&[CheckState::Passed])
}

fn failed() -> PrDetail {
    checks(&[CheckState::Failed])
}

fn running() -> PrDetail {
    checks(&[CheckState::Running])
}

fn conflicting(pr: PrDetail) -> PrDetail {
    PrDetail {
        mergeable: Mergeable::Conflicts,
        ..pr
    }
}

fn dropped() -> PrDetail {
    let mut pr = passed();
    pr.merging.dropped = Some(Dropped::ChecksFailed);
    pr
}

fn merged() -> PrDetail {
    PrDetail {
        state: PrState::Merged,
        ..running()
    }
}

fn reviewed(verdict: &str, pr: PrDetail) -> PrDetail {
    let review = json!({"id": "1", "author": "jo", "verdict": verdict, "body": ""});
    PrDetail {
        reviews: vec![serde_json::from_value(review).unwrap()],
        ..pr
    }
}

fn wait(what: Awaited) -> Wait {
    let text = match &what {
        Awaited::Checks { .. } => "checks",
        Awaited::Review { .. } => "a review",
        Awaited::Time => "5 minutes",
        _ => "\"One\"",
    };
    Wait {
        id: WaitId::made_at(BEGAN),
        what,
        text: text.into(),
        until_ms: LIMIT,
    }
}

fn its(known: PrDetail) -> ItsPullRequest {
    ItsPullRequest {
        known,
        failure_told: None,
    }
}

fn unheard(news: &str, is_a_review: bool, is_a_result: bool) -> Unheard {
    Unheard {
        id: Some("pr:1".into()),
        is: News::ItsPullRequest(vec![PrNews {
            pr: None,
            news: news.into(),
            fails: false,
            conflicts: false,
            was_dropped: false,
            is_a_review,
            is_a_result,
        }]),
    }
}

#[derive(Clone, Debug)]
enum Then {
    Nothing,
    Hears(Box<PrDetail>),
    HearsOutdated(Box<PrDetail>),
    Looked,
    LookedOutdated,
}

fn hears(pr: PrDetail) -> Then {
    Then::Hears(Box::new(pr))
}

fn hears_outdated(pr: PrDetail) -> Then {
    Then::HearsOutdated(Box::new(pr))
}

fn decided(
    waits: &[Awaited],
    unheard: &[Unheard],
    known: &PrDetail,
    then: Then,
    now_ms: u64,
) -> Decided {
    let waits: Vec<_> = waits.iter().cloned().map(wait).collect();
    let is_outdated = matches!(then, Then::HearsOutdated(_) | Then::LookedOutdated);
    let has_looked = matches!(then, Then::Looked | Then::LookedOutdated);
    let pr = match then {
        Then::Nothing => None,
        Then::Hears(pr) | Then::HearsOutdated(pr) => Some(pr),
        Then::Looked | Then::LookedOutdated => Some(Box::new(known.clone())),
    };
    let fact = pr.map(|pr| {
        Fact::PullRequests(vec![Seen {
            outdated: is_outdated.then(|| pr.head.clone()),
            pr,
            looked: has_looked.then(|| Looked {
                at_ms: now_ms,
                waits: waits.iter().map(|wait| wait.id).collect(),
            }),
        }])
    });
    decided_with(waits, unheard, known, fact, now_ms)
}

fn decided_with(
    waits: Vec<Wait>,
    unheard: &[Unheard],
    known: &PrDetail,
    fact: Option<Fact>,
    now_ms: u64,
) -> Decided {
    let mut summary = summary(json!({}));
    summary.pr = Some(known.short());
    let known = Known {
        summary: &summary,
        hold: &Hold::default(),
        waits: &waits,
        its: vec![its(known.clone())],
        approvals: &[],
        unheard: unheard.to_vec(),
        now_ms,
    };
    decides(known, fact.as_ref())
}

fn saw(pr: PrDetail, looked: Option<Looked>) -> Seen {
    Seen {
        pr: Box::new(pr),
        outdated: None,
        looked,
    }
}

fn second(pr: PrDetail) -> PrDetail {
    PrDetail {
        number: 2,
        url: "https://github.com/acme/api/pull/2".to_owned(),
        ..pr
    }
}

const FAILS: &str = "Checks failed on #1: 0. Fix only the failures this pull request caused, and never \
skip a check.";

#[rustfmt::skip]
#[test]
fn a_wait_for_its_pull_request_ends_with_all_that_wasnt_heard_of_it() {
    use Then::{Looked, LookedOutdated, Nothing};
    const PASSED: &str = "The check passed on #1.";
    const APPROVED: &str = "jo approved #1.";
    const MERGED: &str = "#1 was merged.";
    let approved = |pr| reviewed("approved", pr);
    let none = || pr(json!({}));
    let one = || checks(&[CheckState::Passed, CheckState::Running]);
    let (check, review, both) = (&[CHECKS][..], &[REVIEW][..], &[CHECKS, REVIEW][..]);
    let was_reviewed = [unheard(APPROVED, true, false)];
    let has_failed = [unheard("Checks failed: 0.", false, true)];
    let was_merged = [unheard(MERGED, false, true)];
    let conflicts = [unheard("It conflicts.", false, false)];
    let nothing = &[][..];
    for (case, waits, unheard, known, then, told) in [
        ("they pass", check, nothing, running(), hears(passed()), Some(PASSED)),
        ("they fail", check, nothing, running(), hears(failed()), Some(FAILS)),
        ("they had failed", check, nothing, failed(), Looked, Some(FAILS)),
        ("nobody looked since it began", check, nothing, failed(), Nothing, None),
        ("what was known comes again", check, nothing, failed(), hears(failed()), None),
        ("they had failed, unheard", check, &has_failed, failed(), Looked, Some("Checks failed: 0.")),
        ("they had failed, unheard, and nobody looked", check, &has_failed, failed(), Nothing, None),
        ("they had failed before the push, unheard", check, &has_failed, failed(), LookedOutdated, None),
        ("those of a newer commit run", check, &has_failed, running(), Looked, None),
        ("a newer commit was pushed since they failed", check, nothing, failed(), LookedOutdated, None),
        ("those before the push fail", check, nothing, running(), hears_outdated(failed()), None),
        ("those before the push pass", check, nothing, running(), hears_outdated(passed()), None),
        ("it's reviewed after a push", both, nothing, running(), hears_outdated(approved(failed())), Some(APPROVED)),
        ("it's merged after a push", both, nothing, running(), hears_outdated(merged()), Some(MERGED)),
        ("they run", check, nothing, running(), Looked, None),
        ("some still run", check, nothing, running(), hears(one()), None),
        ("they may still come", check, nothing, none(), Looked, None),
        ("something else is unheard", check, &conflicts, running(), hears(passed()), Some("It conflicts.\nThe check passed on #1.")),
        ("it's reviewed", review, nothing, running(), hears(approved(running())), Some(APPROVED)),
        ("it was reviewed, unheard", review, &was_reviewed, approved(running()), Nothing, Some(APPROVED)),
        ("it was reviewed, and heard", review, nothing, approved(running()), Looked, None),
        ("only the checks are over", review, nothing, running(), hears(passed()), None),
        ("it's merged", both, nothing, running(), hears(merged()), Some(MERGED)),
        ("it was merged", both, nothing, merged(), Looked, Some(MERGED)),
        ("it was merged, unheard", both, &was_merged, merged(), Nothing, Some(MERGED)),
        ("one ends", both, nothing, running(), hears(approved(running())), Some(APPROVED)),
        ("both end", both, nothing, running(), hears(approved(passed())), Some("jo approved #1. The check passed on #1.")),
        ("both end, one unheard", both, &was_reviewed, approved(running()), hears(approved(passed())), Some("jo approved #1.\nThe check passed on #1.")),
    ] {
        let decided = decided(waits, unheard, &known, then, SOON);
        let Some(told) = told else {
            assert_eq!(decided.over, [], "{case}");
            continue;
        };
        let [over] = decided.over.as_slice() else {
            panic!("{case}: {:?}", decided.over);
        };
        let (_, detail) = over.detail.split_once('\n').unwrap();
        assert_eq!((detail, over.end), (told, WaitEnd::Happened), "{case}");
        assert_eq!(over.takes_in.len(), unheard.len(), "{case}");
        assert_eq!(decided.news, [], "{case}");
    }
}

#[test]
fn checks_never_come_only_if_somebody_looked_late_enough() {
    for (known, then, now, is_over) in [
        (pr(json!({})), Then::Looked, NO_CHECKS_COME, true),
        (pr(json!({})), Then::Looked, NO_CHECKS_COME - 1, false),
        (pr(json!({})), Then::LookedOutdated, NO_CHECKS_COME, false),
        (pr(json!({})), Then::Nothing, NO_CHECKS_COME, false),
        (running(), Then::Looked, NO_CHECKS_COME, false),
    ] {
        let case = format!("{then:?} at {now}, {known:?}");
        let decided = decided(&[CHECKS], &[], &known, then, now);
        let notes: Vec<_> = decided.over.iter().map(|over| &over.note).collect();
        let expected: &[&str] = if is_over { &["#1 has no checks."] } else { &[] };
        assert_eq!(notes, expected, "{case}");
    }
}

#[rustfmt::skip]
#[test]
fn what_no_wait_tells_is_news_of_its_own() {
    use Awaited::Time;
    let asks = |pr| reviewed("changes_requested", pr);
    for (waits, now, is_news, fails, asks_you) in [
        (vec![], asks(failed()), true, true, true),
        (vec![Time], asks(failed()), true, true, true),
        (vec![CHECKS], asks(failed()), false, false, true),
        (vec![REVIEW], asks(failed()), false, false, false),
        (vec![REVIEW], failed(), true, true, false),
        (vec![], passed(), true, false, false),
        (vec![], merged(), true, false, false),
        (vec![], checks(&[CheckState::Running, CheckState::Running]), false, false, false),
    ] {
        let decided = decided(&waits, &[], &running(), hears(now.clone()), SOON);
        let case = format!("{waits:?}, {now:?}");
        assert_eq!(!decided.news.is_empty(), is_news, "{case}");
        assert_eq!(decided.news.iter().any(|it| it.news.fails), fails, "{case}");
        assert_eq!(decided.asks_you.is_some(), asks_you, "{case}");
        assert_eq!(decided.its[0].known, now, "{case}");
    }
}

#[test]
fn checks_of_a_commit_before_the_push_are_no_news() {
    let asks = |pr| reviewed("changes_requested", pr);
    for (now, news) in [
        (failed(), None),
        (passed(), None),
        (asks(failed()), Some("jo asked for changes on #1.")),
        (merged(), Some("#1 was merged.")),
    ] {
        let decided = decided(&[], &[], &running(), hears_outdated(now.clone()), SOON);
        let told = decided.news.into_iter().next();
        let told = told.map(|it| (it.news.news, it.news.fails));
        assert_eq!(told, news.map(|news| (news.to_owned(), false)), "{now:?}");
        assert_eq!(decided.its[0].known, now);
    }
}

#[test]
fn conflicts_and_a_drop_from_the_queue_wake_the_agent_and_say_what_to_do() {
    let at = |head: &str, pr: PrDetail| PrDetail {
        head: head.into(),
        ..pr
    };
    let wakes = |known: &PrDetail, now: PrDetail| {
        let news = decided(&[], &[], known, hears(now), SOON).news;
        let news = news.into_iter().next()?.news;
        news.is_for_the_agent().then(|| news.words())
    };
    let conflicts = format!("#1 has conflicts with its base branch. {RESOLVE}");
    let still = conflicting(passed());
    assert_eq!(wakes(&passed(), still.clone()), Some(conflicts.clone()));
    assert_eq!(wakes(&still, reviewed("approved", still.clone())), None);
    assert_eq!(
        wakes(&still, at("b2", still.clone())),
        Some(format!("The check passed on #1. {conflicts}"))
    );
    assert_eq!(wakes(&still, passed()), None);
    let out = format!("#1 dropped out of the merge queue: its checks failed there. {FIND_OUT_WHY}");
    assert_eq!(wakes(&passed(), dropped()), Some(out));

    let before_the_push = hears_outdated(conflicting(passed()));
    let decided = decided(&[], &[], &running(), before_the_push, SOON);
    assert_eq!(decided.news, []);
}

#[test]
fn a_wait_for_checks_ends_when_conflicts_keep_them_from_running() {
    let none = || pr(json!({}));
    for (case, known, then, is_over) in [
        ("they come", none(), hears(conflicting(none())), true),
        ("they were there", conflicting(none()), Then::Looked, true),
        (
            "checks run anyway",
            running(),
            hears(conflicting(running())),
            false,
        ),
        (
            "it was pushed since",
            conflicting(none()),
            Then::LookedOutdated,
            false,
        ),
    ] {
        let decided = decided(&[CHECKS], &[], &known, then, SOON);
        let notes: Vec<_> = decided.over.iter().map(|over| &over.note).collect();
        let told = ["#1 has conflicts with its base branch."];
        assert_eq!(notes, &told[..usize::from(is_over)], "{case}");
    }
}

#[test]
fn you_hear_what_the_agent_left() {
    for (known, told) in [
        (failed(), "Checks still fail on #1: 0."),
        (
            conflicting(failed()),
            "#1 still has conflicts with its base branch.",
        ),
        (dropped(), "#1 is still out of the merge queue."),
    ] {
        let decided = decided(&[], &[], &known, Then::Looked, SOON);
        assert_eq!(decided.asks_you.as_deref(), Some(told));
    }
}

#[test]
fn what_was_known_is_no_news() {
    let decided = decided(&[], &[], &failed(), hears(failed()), SOON);
    assert_eq!(decided, Decided::default());
}

#[test]
fn a_second_pull_request_isnt_the_first_one_reopened() {
    let second = pr(json!({"number": 2, "url": "https://github.com/acme/api/pull/2"}));
    let decided = decided(&[], &[], &merged(), hears(second), SOON);
    assert_eq!((decided.news, decided.asks_you), (vec![], None));
    let [EventKind::PrChanged { note, .. }] = decided.events.as_slice() else {
        panic!("{:?}", decided.events);
    };
    assert_eq!(note, "Opened pull request #2.");
}

fn decided_of_two(waits: Vec<Wait>, seen: Vec<Seen>) -> Decided {
    let (one, two) = (running(), second(running()));
    let mut summary = summary(json!({}));
    summary.has_pull_requests(vec![one.short(), two.short()]);
    summary.waits.clone_from(&waits);
    let known = Known {
        summary: &summary,
        hold: &Hold::default(),
        waits: &waits,
        its: vec![its(one), its(two)],
        approvals: &[],
        unheard: vec![],
        now_ms: SOON,
    };
    decides(known, Some(&Fact::PullRequests(seen)))
}

#[test]
fn several_that_fail_at_once_are_each_told_and_known() {
    let seen = vec![saw(failed(), None), saw(second(failed()), None)];
    let decided = decided_of_two(vec![], seen);
    let told: Vec<_> = decided
        .news
        .iter()
        .map(|it| it.news.news.as_str())
        .collect();
    assert_eq!(told, ["Checks failed on #1: 0.", "Checks failed on #2: 0."]);
    let shown: Vec<_> = decided.news.iter().map(|it| it.shown_by).collect();
    assert_eq!(shown, [0, 1], "each beside its own line");
    let known: Vec<_> = decided.its.iter().map(|its| its.known.number).collect();
    assert_eq!(known, [1, 2]);
}

#[test]
fn a_wait_for_one_pull_request_isnt_ended_by_another() {
    let of = |number| PrId::new("acme/api", number).ok();
    let (one, two) = (saw(passed(), None), saw(second(passed()), None));
    for (waits_for, seen, ends) in [
        (of(1), &one, true),
        (of(1), &two, false),
        (of(2), &two, true),
        (None, &two, true),
    ] {
        let case = format!("{waits_for:?} as #{}", seen.pr.number);
        let waits = vec![wait(Awaited::Checks { pr: waits_for })];
        let decided = decided_of_two(waits, vec![seen.clone()]);
        assert_eq!(decided.over.len(), usize::from(ends), "{case}");
        assert_eq!(decided.news.is_empty(), ends, "{case}");
    }
}

#[test]
fn one_thats_already_broken_when_its_found_wakes_the_agent() {
    for (pr, wakes) in [
        (failed(), true),
        (conflicting(passed()), true),
        (running(), false),
        (passed(), false),
    ] {
        let decided = decided(&[], &[], &running(), hears(second(pr.clone())), SOON);
        let is_told = decided.news.iter().any(|it| it.news.is_for_the_agent());
        assert_eq!(is_told, wakes, "{pr:?}");
    }
}

#[rustfmt::skip]
#[test]
fn checks_still_fail_only_when_nothing_more_can_come() {
    let task = json!([{"id": "b", "subject": "Run the tests"}]);
    let waits = json!([wait(CHECKS)]);
    let (at_rest, free) = (json!({}), Hold::default());
    let mut held = Hold::default();
    held.set(WaitsForYou::YouStoppedIt);
    for (state, hold, known, told, outdated, tells) in [
        (at_rest.clone(), &free, failed(), None, None, true),
        (at_rest.clone(), &free, failed(), None, Some("a0"), true),
        (at_rest.clone(), &free, failed(), Some("a0"), None, true),
        (at_rest.clone(), &free, failed(), None, Some("a1"), false),
        (at_rest.clone(), &free, failed(), Some("a1"), None, false),
        (at_rest.clone(), &free, running(), None, None, false),
        (at_rest.clone(), &free, merged(), None, None, false),
        (at_rest, &held, failed(), None, None, false),
        (json!({"failed": true}), &free, failed(), None, None, false),
        (json!({"running": true}), &free, failed(), None, None, false),
        (json!({"due": true}), &free, failed(), None, None, false),
        (json!({"background": task}), &free, failed(), None, None, false),
        (json!({"waits": waits}), &free, failed(), None, None, false),
        (json!({"wake_ups": [{"id": "c", "at_ms": 9}]}), &free, failed(), None, None, false),
        (json!({"sign_in": "Sign in"}), &free, failed(), None, None, false),
        (json!({"paused_until_ms": 9}), &free, failed(), None, None, false),
        (json!({"question": QuestionId::made_at(1)}), &free, failed(), None, None, false),
        (json!({"archived": "by_hand"}), &free, failed(), None, None, false),
    ] {
        let case = format!("{state}, {told:?}, {outdated:?}, {known:?}");
        let mut summary = summary(state);
        summary.pr = Some(known.short());
        let its_thread = Known {
            summary: &summary,
            hold,
            waits: &[],
            its: vec![ItsPullRequest {
                known: known.clone(),
                failure_told: told.map(str::to_owned),
            }],
            approvals: &[],
                unheard: vec![],
            now_ms: SOON,
        };
        let looked = Looked { at_ms: SOON, waits: vec![] };
        let fact = Fact::PullRequests(vec![Seen {
            pr: Box::new(known),
            outdated: outdated.map(str::to_owned),
            looked: Some(looked),
        }]);
        let decided = decides(its_thread, Some(&fact));
        assert_eq!(decided.asks_you.is_some(), tells, "{case}");
        let now_told = decided.its.into_iter().next().and_then(|its| its.failure_told);
        assert_eq!(now_told.as_deref(), tells.then_some("a1"), "{case}");
    }
}

#[rustfmt::skip]
#[test]
fn a_wait_for_its_pull_request_ends_when_github_is_turned_off() {
    let all = [CHECKS, REVIEW, Awaited::Time];
    let waits = all.map(wait).to_vec();
    let decided = decided_with(waits, &[], &running(), Some(Fact::GitHubIsOff), SOON);
    let over: Vec<_> = decided.over.iter().map(|it| (it.end, &*it.note)).collect();
    let stopped = |what: &str| format!("GitHub was removed, so it stopped waiting for {what}.");
    let notes = [stopped("checks"), stopped("a review")];
    assert_eq!(over, notes.each_ref().map(|it| (WaitEnd::Cancelled, &**it)));
    assert_eq!(decided.news, []);
}

#[test]
fn time_ends_a_wait_that_nothing_else_ended() {
    let one = Awaited::Threads {
        threads: vec![thread(1)],
    };
    for (what, now, end, note) in [
        (Awaited::Time, LIMIT - 1, None, ""),
        (
            Awaited::Time,
            LIMIT,
            Some(WaitEnd::Happened),
            "60 minutes passed.",
        ),
        (
            CHECKS,
            LIMIT,
            Some(WaitEnd::TooLate),
            "Still nothing from checks, so it stopped waiting.",
        ),
        (
            REVIEW,
            LIMIT,
            Some(WaitEnd::TooLate),
            "Still nothing from a review, so it stopped waiting.",
        ),
        (one.clone(), LIMIT - 1, None, ""),
        (
            one,
            LIMIT,
            Some(WaitEnd::TooLate),
            "Still nothing from \"One\", so it stopped waiting.",
        ),
        (
            Awaited::Unknown,
            LIMIT,
            Some(WaitEnd::TooLate),
            "Still nothing from \"One\", so it stopped waiting.",
        ),
    ] {
        let decided = decided(
            std::slice::from_ref(&what),
            &[],
            &running(),
            Then::Nothing,
            now,
        );
        let over = decided.over.first();
        assert_eq!(over.map(|over| over.end), end, "{what:?}");
        assert_eq!(over.map_or("", |over| &over.note), note, "{what:?}");
    }
}

fn thread(at: u64) -> ThreadId {
    format!("{at:026}").parse().unwrap()
}

fn other(at: u64, goes_on: bool, needs_you: bool) -> (ThreadId, Other) {
    let is = format!("{at} is there");
    let other = Other::There {
        title: at.to_string(),
        line: 5,
        goes_on,
        needs_you,
        is,
    };
    (thread(at), other)
}

fn told_of(
    what: Awaited,
    are: impl IntoIterator<Item = (ThreadId, Other)>,
    unheard: &[Unheard],
) -> Decided {
    let (are, wait) = (are.into_iter().collect(), wait(what));
    let waits = vec![wait.id];
    let fact = Some(Fact::Others { waits, are });
    decided_with(vec![wait], unheard, &running(), fact, SOON)
}

fn news(at: u64, line: Option<u64>, needs_you: bool, was_stopped: bool) -> Unheard {
    Unheard {
        id: Some(format!("over:{at}")),
        is: News::Another {
            thread: thread(at),
            line,
            needs_you,
            was_stopped,
            words: format!("news of {at}"),
        },
    }
}

#[rustfmt::skip]
#[test]
fn a_wait_for_threads_ends_when_none_goes_on_or_one_needs_you() {
    let gone = |at| (thread(at), Other::Deleted);
    let (goes_on, is_over, needs_you) = (
        |at| other(at, true, false),
        |at| other(at, false, false),
        |at| other(at, false, true),
    );
    let finished = "\"One\" are finished.";
    for (case, others, unheard, note, takes) in [
        ("both go on", vec![goes_on(1), goes_on(2)], vec![], None, 0),
        ("one goes on", vec![is_over(1), goes_on(2)], vec![], None, 0),
        ("one isn't known", vec![is_over(1)], vec![], None, 0),
        ("both are over", vec![is_over(1), is_over(2)], vec![], Some(finished), 0),
        ("one needs you", vec![needs_you(1), goes_on(2)], vec![], Some("\"1\" needs you."), 0),
        ("one is gone", vec![gone(1), goes_on(2)], vec![], Some("\"One\" can't be waited for: it was deleted."), 0),
        ("one asked before", vec![is_over(1), goes_on(2)], vec![news(1, Some(4), true, false)], Some("\"1\" needs you."), 1),
        ("one that asked goes on", vec![goes_on(1), goes_on(2)], vec![news(1, Some(4), true, false)], None, 0),
        ("one has answered since", vec![is_over(1), goes_on(2)], vec![news(1, Some(3), true, false), news(1, Some(4), false, false)], None, 0),
        ("there's news of both", vec![is_over(1), is_over(2)], vec![news(1, Some(5), false, false), news(2, None, false, false)], Some(finished), 2),
        ("there's newer news", vec![is_over(1), is_over(2)], vec![news(1, Some(6), false, false)], Some(finished), 0),
        ("there's news of another", vec![is_over(1), is_over(2)], vec![news(3, Some(5), false, false)], Some(finished), 0),
    ] {
        let what = Awaited::Threads {
            threads: vec![thread(1), thread(2)],
        };
        let decided = told_of(what, others, &unheard);
        let over = decided.over.first();
        assert_eq!(over.map(|over| over.note.as_str()), note, "{case}");
        assert_eq!(over.map_or(0, |over| over.takes_in.len()), takes, "{case}");
        let told = over.map_or("", |over| over.detail.as_str());
        assert_eq!(told.matches("news of").count(), takes, "{case}");
    }
}

#[test]
fn a_thread_that_was_deleted_isnt_told_of_again() {
    let one = thread(1);
    let what = Awaited::Threads { threads: vec![one] };
    for (was_stopped, times) in [(true, 0), (false, 1)] {
        let waiting = [news(1, Some(9), false, was_stopped)];
        let decided = told_of(what.clone(), [(one, Other::Deleted)], &waiting);
        let [over] = decided.over.as_slice() else {
            panic!("{:?}", decided.over);
        };
        assert_eq!(over.takes_in, ["over:1"]);
        assert_eq!(over.detail.matches("news of 1").count(), times);
        assert_eq!(over.covers[&one], SeenThread::DELETED);
    }
}

#[test]
fn what_was_seen_before_a_wait_began_doesnt_end_it() {
    let (one, is_over) = other(1, false, false);
    let what = Awaited::Threads { threads: vec![one] };
    let fact = Fact::Others {
        waits: vec![WaitId::made_at(BEGAN)],
        are: [(one, is_over)].into(),
    };
    let decided = decided_with(vec![wait(what)], &[], &running(), Some(fact), SOON);
    assert_eq!(decided.over, []);
}

#[test]
fn each_wait_for_a_thread_that_asked_ends() {
    let (one, asked) = other(1, false, false);
    let (two, goes_on) = other(2, true, false);
    let waits = [vec![one], vec![one, two]].map(|threads| wait(Awaited::Threads { threads }));
    let fact = Fact::Others {
        waits: waits.iter().map(|wait| wait.id).collect(),
        are: [(one, asked), (two, goes_on)].into(),
    };
    let unheard = [news(1, Some(4), true, false)];
    let decided = decided_with(waits.to_vec(), &unheard, &running(), Some(fact), SOON);
    let notes: Vec<_> = decided.over.iter().map(|over| over.note.as_str()).collect();
    assert_eq!(notes, ["\"1\" needs you."; 2]);
    let told = decided.over.iter().map(|over| over.takes_in.len());
    assert_eq!(told.sum::<usize>(), 1, "but its news is told once");
}

#[test]
fn an_early_look_that_arrives_late_doesnt_say_that_checks_never_come() {
    for (at_ms, is_over) in [(NO_CHECKS_COME - 1, false), (NO_CHECKS_COME, true)] {
        let waits = vec![wait(CHECKS)];
        let known = pr(json!({}));
        let looked = Looked {
            at_ms,
            waits: vec![waits[0].id],
        };
        let fact = Fact::PullRequests(vec![saw(known.clone(), Some(looked))]);
        let decided = decided_with(waits, &[], &known, Some(fact), NO_CHECKS_COME + 1);
        assert_eq!(!decided.over.is_empty(), is_over, "looked at {at_ms}");
    }
}

#[test]
fn a_newer_fact_takes_the_place_of_what_it_covers() {
    let ids = [1, 2].map(WaitId::made_at);
    let looked = |waits: &[WaitId]| Looked {
        at_ms: SOON,
        waits: waits.to_vec(),
    };
    let hears = |pr| Fact::PullRequests(vec![saw(pr, None)]);
    let looks = |waits| Fact::PullRequests(vec![saw(running(), Some(looked(waits)))]);
    let both = || Fact::PullRequests(vec![saw(running(), None), saw(second(running()), None)]);
    let built = |ended| {
        let of = Watched::of_url("https://github.com/acme/api/actions/runs/7").unwrap();
        let is = Built {
            of,
            name: "Release".into(),
            checks: vec![],
            ended,
            approval: None,
            attempt: 1,
        };
        let (at_ms, is) = (SOON, Box::new(is));
        Fact::Built { at_ms, is }
    };
    let (failed, passed_since) = (Some(Ended::Failed), Some(Ended::Passed));
    for (newer, older, replaces) in [
        (built(failed), built(None), true),
        (built(passed_since), built(failed), true),
        (built(None), built(failed), false),
        (hears(passed()), hears(running()), true),
        (looks(&ids), looks(&ids[..1]), true),
        (looks(&ids[..1]), looks(&ids), false),
        (hears(passed()), looks(&ids), false),
        (hears(second(passed())), hears(running()), false),
        (both(), hears(second(running())), true),
        (hears(running()), both(), false),
    ] {
        assert_eq!(newer.replaces(&older), replaces, "{newer:?}, {older:?}");
    }
}

#[test]
fn a_wait_for_a_build_ends_with_how_it_went_and_no_other_does() {
    use Ended::{Failed, NotFound, Passed};
    let run = |at: u64| Watched::Run {
        repository: "acme/api".into(),
        run: at,
    };
    let commit = Watched::commit("acme/api", &"a".repeat(40)).unwrap();
    let ends = |of: &Watched, said_of: &Watched, ended, now_ms| {
        let waits = vec![wait(Awaited::Build { of: of.clone() })];
        let is = Box::new(Built {
            of: said_of.clone(),
            name: "Release".into(),
            checks: vec![],
            ended,
            approval: None,
            attempt: 1,
        });
        let fact = Fact::Built { at_ms: now_ms, is };
        let decided = decided_with(waits, &[], &running(), Some(fact), now_ms);
        assert_eq!(decided.news, []);
        let over = decided.over.first().cloned();
        over.map(|over| (over.end, over.note))
    };
    let happened = |note: &str| Some((WaitEnd::Happened, note.to_owned()));
    let one = run(1);
    assert_eq!(
        ends(&one, &one, Some(Failed), SOON),
        happened("Release failed.")
    );
    assert_eq!(
        ends(&one, &one, Some(Passed), SOON),
        happened("Release passed.")
    );
    assert_eq!(
        ends(&one, &one, Some(NotFound), SOON),
        happened("GitHub can't find Release.")
    );
    assert_eq!(ends(&one, &one, None, BEGAN + 90_000), None, "it's queued");
    assert_eq!(ends(&one, &run(2), Some(Failed), SOON), None);
    assert_eq!(
        ends(&commit, &commit, None, BEGAN + 1),
        None,
        "they may still come"
    );
    let none = happened("aaaaaaa has no checks.");
    assert_eq!(ends(&commit, &commit, None, BEGAN + 90_000), none);
}

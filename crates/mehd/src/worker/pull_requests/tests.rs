use super::*;
use meh_proto::pr::{Check, CheckState, MergeMethod, Mergeable, Review, Verdict};
use serde_json::json;

fn given_up(change: serde_json::Value) -> bool {
    let mut summary = json!({
        "seq": 1, "title": "t", "profile": meh_proto::id::ProfileId::made_at(1),
        "choice": {"model": "m", "effort": null}, "parent": null, "running": false,
        "question": null, "waiting_since_ms": null, "paused_until_ms": null,
        "auto_resume": false, "failed": false, "pr": null, "last_active_ms": 1,
        "usage": meh_proto::event::Usage::default(),
    });
    let changes = change.as_object().unwrap().clone();
    summary.as_object_mut().unwrap().extend(changes);
    has_given_up(&serde_json::from_value(summary).unwrap())
}

#[test]
fn an_agent_has_given_up_on_checks_only_when_nothing_more_can_come() {
    assert!(given_up(json!({})));
    assert!(given_up(json!({"failed": true})));
    let task = json!([{"id": "b", "subject": "Run the tests"}]);
    let waits = json!([{"id": meh_proto::id::WaitId::made_at(1), "for": {"what": "checks"}, "text": "checks", "until_ms": 9}]);
    for may_go_on in [
        json!({"running": true}),
        json!({"due": true}),
        json!({"background": task}),
        json!({"waits": waits}),
        json!({"wake_ups": [{"id": "c", "at_ms": 9}]}),
        json!({"sign_in": "Sign in"}),
        json!({"paused_until_ms": 9}),
        json!({"question": meh_proto::id::QuestionId::made_at(1)}),
        json!({"archived": "by_hand"}),
    ] {
        assert!(!given_up(may_go_on.clone()), "{may_go_on}");
    }
}

fn summary(waits: &[&str]) -> Summary {
    let waits = waits.iter().map(|what| {
        let id = meh_proto::id::WaitId::made_at(1);
        json!({"id": id, "for": {"what": what}, "text": what, "until_ms": 9})
    });
    let summary = json!({
        "seq": 1, "title": "t", "profile": meh_proto::id::ProfileId::made_at(1),
        "choice": {"model": "m", "effort": null}, "parent": null, "running": false,
        "question": null, "waiting_since_ms": null, "paused_until_ms": null,
        "auto_resume": false, "failed": false, "pr": null, "last_active_ms": 1,
        "usage": meh_proto::event::Usage::default(), "waits": waits.collect::<Vec<_>>(),
    });
    serde_json::from_value(summary).unwrap()
}

fn pr(number: u64, change: serde_json::Value) -> PrDetail {
    let mut pr = json!({
        "number": number, "url": format!("https://github.com/acme/api/pull/{number}"),
        "title": "t", "branch": "b", "state": "open", "checks": [], "reviews": [],
        "comments": [], "mergeable": "yes", "changes_requested": false,
    });
    let changes = change.as_object().unwrap().clone();
    pr.as_object_mut().unwrap().extend(changes);
    serde_json::from_value(pr).unwrap()
}

fn known(pr: PrDetail) -> ItsPullRequest {
    ItsPullRequest {
        before_review: Some(pr.clone()),
        known: pr,
        failure_told: None,
    }
}

#[test]
fn the_agent_hears_what_none_of_its_waits_will_tell() {
    let before = pr(1, json!({}));
    let now = pr(
        1,
        json!({
            "checks": [{"name": "test", "state": "failed", "url": null}],
            "reviews": [{"id": "1", "author": "jo", "verdict": "changes_requested", "body": ""}],
            "mergeable": "conflicts",
        }),
    );
    let its = known(before);
    let (review, checks) = ("jo asked for changes on #1.", "Checks failed: test.");
    let conflicts = "#1 has conflicts with its base branch.";
    for (waits, told, fails, asks_you) in [
        (vec![], vec![review, checks, conflicts], true, true),
        (vec!["time"], vec![review, checks, conflicts], true, true),
        (vec!["checks"], vec![review, conflicts], false, true),
        (vec!["review"], vec![checks, conflicts], true, false),
        (vec!["checks", "review"], vec![conflicts], false, false),
    ] {
        let heard = whats_new(&now, Some(&its), &summary(&waits), 1);
        let news = told.join(" ");
        assert_eq!(heard.told, Some(Told { news, fails }), "{waits:?}");
        assert_eq!(heard.asks_you.is_some(), asks_you, "{waits:?}");
        let ends = waits.iter().filter(|what| **what != "time").count();
        assert_eq!((heard.events.len(), heard.over.len()), (3, ends));
    }

    let merged = pr(1, json!({"state": "merged"}));
    for waits in ["checks", "review"] {
        let heard = whats_new(&merged, Some(&its), &summary(&[waits]), 1);
        assert_eq!((heard.told, heard.events.len()), (None, 1), "{waits}");
    }
}

#[test]
fn a_second_pull_request_isnt_the_first_one_reopened() {
    let first = pr(1, json!({"state": "merged"}));
    let heard = whats_new(&pr(2, json!({})), Some(&known(first)), &summary(&[]), 1);
    assert_eq!((heard.told, heard.asks_you), (None, None));
    let [EventKind::PrChanged { note, .. }] = heard.events.as_slice() else {
        panic!("{:?}", heard.events);
    };
    assert_eq!(note, "Opened pull request #2.");
}

fn with_checks(checks: &[CheckState]) -> PrDetail {
    let check = |(at, state): (usize, &CheckState)| Check {
        name: format!("check {at}"),
        state: *state,
        url: None,
    };
    PrDetail {
        node: String::new(),
        number: 482,
        url: String::new(),
        title: String::new(),
        branch: String::new(),
        state: PrState::Open,
        checks: checks.iter().enumerate().map(check).collect(),
        reviews: vec![],
        comments: vec![],
        mergeable: Mergeable::Yes,
        changes_requested: false,
        size: None,
        yours: true,
        head: String::new(),
        merges_by: MergeMethod::Merge,
        from: "acme/api".into(),
    }
}

#[test]
fn checks_are_over_when_they_say_so_or_never_come() {
    use CheckState::{Failed, Passed, Running};
    let over = |checks: &[CheckState], after| over_checks(&with_checks(checks), 0, after);
    assert_eq!(over(&[Passed, Running], NO_CHECKS_MS), None);
    assert_eq!(over(&[Passed, Passed], 1).unwrap(), "Both checks passed.");
    assert_eq!(
        over(&[Passed, Failed], 1).unwrap(),
        "Checks failed: check 1."
    );
    assert_eq!(over(&[], 1), None, "GitHub may not know them yet");
    assert_eq!(over(&[], NO_CHECKS_MS).unwrap(), "#482 has no checks.");
    let mut merged = with_checks(&[Running]);
    merged.state = PrState::Merged;
    assert_eq!(over_checks(&merged, 0, 1).unwrap(), "#482 was merged.");
}

#[test]
fn only_a_review_or_comment_ends_a_wait_for_one() {
    let before = with_checks(&[CheckState::Running]);
    let mut now = with_checks(&[CheckState::Passed]);
    assert_eq!(over_review(&now, &before), None);
    now.reviews.push(Review {
        id: "1".into(),
        author: "maria".into(),
        verdict: Verdict::Approved,
        body: String::new(),
    });
    assert_eq!(over_review(&now, &before).unwrap(), "maria approved #482.");
}

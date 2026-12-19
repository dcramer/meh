use super::*;
use crate::{
    event::{Archived, Awaited, BackgroundTask, CutOff, Wait, WakeUp},
    id::{QuestionId, WaitId},
};
use serde_json::{Value, json};

fn from_today(change: Value) -> Summary {
    let mut json = json!({
        "seq": 3, "title": "Fix race", "profile": "00000000000000000000000001",
        "choice": {"model": "opus", "effort": null}, "parent": null, "running": false,
        "question": null, "waiting_since_ms": null, "paused_until_ms": null, "auto_resume": false,
        "failed": false, "pr": null, "last_active_ms": 1,
        "usage": crate::event::Usage::default(),
    });
    for (name, value) in change.as_object().unwrap() {
        json[name] = value.clone();
    }
    serde_json::from_value(json).unwrap()
}

fn a_wait() -> Vec<Wait> {
    vec![Wait {
        id: WaitId::made_at(1),
        what: Awaited::Checks,
        text: "checks on #482".into(),
        until_ms: 9,
    }]
}

fn a_wake_up() -> Vec<WakeUp> {
    vec![WakeUp {
        id: "c".into(),
        text: String::new(),
        at_ms: Some(7),
    }]
}

fn a_task() -> Vec<BackgroundTask> {
    vec![BackgroundTask {
        id: "b".into(),
        subject: "Run the tests".into(),
        since_ms: None,
    }]
}

fn a_pull_request(state: PrState, checks: Checks) -> PullRequest {
    PullRequest {
        number: 482,
        url: String::new(),
        state,
        checks,
        changes_requested: false,
    }
}

type Change = (&'static str, fn(&mut Summary));
type Row = (&'static [Change], Option<Need>, Doing, bool, Mark);

const RUNS: Change = ("runs", |it| it.running = true);
const BLOCKED: Change = ("held up", |it| {
    (it.running, it.blocked) = (true, true);
    it.question = Some(QuestionId::made_at(1));
});
const TASK: Change = ("task", |it| it.background = a_task());
const ASKS: Change = ("asks", |it| it.question = Some(QuestionId::made_at(1)));
const SIGNED_OUT: Change = ("signed out", |it| it.sign_in = Some("Sign in".into()));
const LIMIT: Change = ("limit", |it| {
    (it.paused_until_ms, it.auto_resume) = (Some(5), true);
});
const STAYS_PAUSED: Change = ("stays paused", |it| it.paused_until_ms = Some(5));
const DUE: Change = ("due", |it| it.due = true);
const HELD: Change = ("held", |it| it.held = Some(HeldBy::Update));
const WAITS: Change = ("waits", |it| it.waits = a_wait());
const PLANS: Change = ("plans", |it| it.wake_ups = a_wake_up());
const FAILED: Change = ("failed", |it| it.failed = true);
const ARCHIVED: Change = ("archived", |it| it.archived = Some(Archived::ByHand));
const MERGED: Change = ("merged", |it| {
    it.pr = Some(a_pull_request(PrState::Merged, Checks::Passing));
});
const CHECKS_FAIL: Change = ("checks fail", |it| {
    it.pr = Some(a_pull_request(PrState::Open, Checks::Failing));
});

fn with(changes: &[Change]) -> Summary {
    let mut summary = from_today(json!({}));
    changes.iter().for_each(|(_, change)| change(&mut summary));
    summary
}

#[test]
fn every_state_and_what_comes_before_what() {
    use super::Later::{AfterYou, Held, Paused, Waiting, WakeUp};
    use Doing::{Archived, Later, Over, Starting, Working};
    use Mark::{Done, Failed, Idle, NeedsYou, Running};
    use Need::{Answer, SignIn};
    use Work::{Background, HeldUp, Turn};
    let pause = |goes_on| {
        Later(Paused(Pause {
            until_ms: 5,
            why: PausedBy::Limit,
            goes_on,
        }))
    };
    let held = Later(Held(HeldBy::Update));
    let waiting = Later(Waiting { first_ms: Some(9) });
    let planned = Later(WakeUp { first_ms: Some(7) });
    let either = Later(Waiting { first_ms: Some(7) });
    let table: &[Row] = &[
        (&[], None, Over, false, Idle),
        (&[FAILED], None, Over, false, Failed),
        (&[MERGED], None, Over, false, Done),
        (&[MERGED, FAILED], None, Over, false, Done),
        (&[CHECKS_FAIL], None, Over, false, Failed),
        (&[RUNS], None, Working(Turn), true, Running),
        (&[RUNS, WAITS, MERGED], None, Working(Turn), true, Running),
        (&[RUNS, ASKS], Some(Answer), Working(Turn), true, NeedsYou),
        (&[BLOCKED], Some(Answer), Working(HeldUp), false, NeedsYou),
        (
            &[BLOCKED, TASK],
            Some(Answer),
            Working(Turn),
            false,
            NeedsYou,
        ),
        (&[TASK], None, Working(Background), true, Running),
        (&[TASK, FAILED], None, Working(Background), false, Running),
        (
            &[TASK, FAILED, WAITS],
            None,
            Working(Background),
            true,
            Running,
        ),
        (
            &[TASK, FAILED, DUE],
            None,
            Working(Background),
            true,
            Running,
        ),
        (&[TASK, LIMIT], None, Working(Background), true, Running),
        (
            &[TASK, SIGNED_OUT],
            Some(SignIn),
            Working(Background),
            false,
            NeedsYou,
        ),
        (
            &[TASK, ASKS],
            Some(Answer),
            Working(Background),
            false,
            NeedsYou,
        ),
        (
            &[TASK, ASKS, WAITS],
            Some(Answer),
            Working(Background),
            true,
            NeedsYou,
        ),
        (&[DUE], None, Starting, true, Running),
        (&[DUE, FAILED], None, Starting, true, Running),
        (&[DUE, MERGED], None, Starting, true, Running),
        (&[DUE, WAITS], None, Starting, true, Running),
        (&[DUE, ASKS], Some(Answer), Starting, true, NeedsYou),
        (&[DUE, HELD], None, held, true, Mark::Waiting),
        (&[HELD], None, held, true, Mark::Waiting),
        (&[DUE, HELD, FAILED], None, held, true, Mark::Waiting),
        (&[DUE, HELD, WAITS], None, held, true, Mark::Waiting),
        (&[DUE, HELD, ASKS], Some(Answer), held, true, NeedsYou),
        (&[TASK, HELD], None, held, true, Mark::Waiting),
        (&[TASK, DUE, HELD], None, held, true, Mark::Waiting),
        (&[TASK, DUE, HELD, WAITS], None, held, true, Mark::Waiting),
        (&[TASK, HELD, ASKS], Some(Answer), held, true, NeedsYou),
        (&[TASK, HELD, RUNS], None, Working(Turn), true, Running),
        (&[HELD, RUNS], None, Working(Turn), true, Running),
        (&[HELD, LIMIT], None, pause(true), true, Mark::Paused),
        (&[DUE, LIMIT], None, pause(true), true, Mark::Paused),
        (
            &[DUE, STAYS_PAUSED],
            None,
            pause(false),
            false,
            Mark::Paused,
        ),
        (
            &[DUE, SIGNED_OUT],
            Some(SignIn),
            Later(AfterYou),
            false,
            NeedsYou,
        ),
        (&[LIMIT, WAITS], None, pause(true), true, Mark::Paused),
        (&[LIMIT, MERGED], None, pause(true), true, Mark::Paused),
        (&[LIMIT, ASKS], Some(Answer), pause(true), true, NeedsYou),
        (
            &[LIMIT, SIGNED_OUT],
            Some(SignIn),
            Later(AfterYou),
            false,
            NeedsYou,
        ),
        (
            &[STAYS_PAUSED, WAITS],
            None,
            pause(false),
            false,
            Mark::Paused,
        ),
        (&[WAITS], None, waiting, true, Mark::Waiting),
        (&[WAITS, PLANS], None, either, true, Mark::Waiting),
        (&[WAITS, MERGED], None, waiting, true, Mark::Waiting),
        (&[WAITS, FAILED], None, waiting, true, Failed),
        (&[WAITS, CHECKS_FAIL], None, waiting, true, Mark::Waiting),
        (&[WAITS, ASKS], Some(Answer), waiting, true, NeedsYou),
        (&[PLANS], None, planned, true, Mark::Waiting),
        (&[PLANS, FAILED], None, planned, false, Failed),
        (&[ASKS], Some(Answer), Later(AfterYou), false, NeedsYou),
        (
            &[SIGNED_OUT],
            Some(SignIn),
            Later(AfterYou),
            false,
            NeedsYou,
        ),
        (
            &[ASKS, SIGNED_OUT],
            Some(SignIn),
            Later(AfterYou),
            false,
            NeedsYou,
        ),
        (&[ARCHIVED], None, Archived, false, Idle),
        (&[ARCHIVED, MERGED, DUE], None, Archived, false, Done),
        (&[ARCHIVED, RUNS, TASK, WAITS], None, Archived, false, Idle),
    ];
    for (changes, needs, doing, goes_on, mark) in table {
        let names: Vec<_> = changes.iter().map(|(name, _)| name).collect();
        let summary = with(changes);
        let now = summary.now();
        assert_eq!((now.needs, now.doing), (*needs, *doing), "{names:?}");
        assert_eq!(summary.goes_on_by_itself(), *goes_on, "{names:?}");
        assert_eq!(summary.mark(), *mark, "{names:?}");
    }
}

#[test]
fn no_fields_together_say_what_cant_be() {
    let all = [
        RUNS,
        BLOCKED,
        TASK,
        ASKS,
        SIGNED_OUT,
        LIMIT,
        STAYS_PAUSED,
        DUE,
        HELD,
        WAITS,
        PLANS,
        FAILED,
        ARCHIVED,
        MERGED,
        CHECKS_FAIL,
    ];
    for these in 0..1_u32 << all.len() {
        let is_in = |(at, _): &(usize, &Change)| these & (1 << at) != 0;
        let some = all.iter().enumerate().filter(is_in);
        let some: Vec<Change> = some.map(|(_, change)| *change).collect();
        let names: Vec<_> = some.iter().map(|(name, _)| name).collect();
        let mut summary = with(&some);
        let (now, goes_on) = (summary.now(), summary.goes_on_by_itself());
        let needs_you = now.needs.is_some();
        let is_over = matches!(now.doing, Doing::Over | Doing::Archived);
        assert!(!(needs_you && is_over), "{names:?}: it needs you");
        assert!(!(goes_on && is_over), "{names:?}: more comes");
        assert!(goes_on || !now.is_in_a_turn() || needs_you, "{names:?}");
        assert!(!now.is_working() || now.is_running(), "{names:?}");
        assert_eq!(needs_you, summary.mark() == Mark::NeedsYou, "{names:?}");
        if summary.archived.is_some() {
            assert_eq!(now.doing, Doing::Archived, "{names:?}");
            assert!(!now.is_working_or_about_to(), "{names:?}");
        } else {
            assert_eq!(now.is_in_a_turn(), summary.running, "{names:?}");
            let has_work = summary.running || !summary.background.is_empty();
            assert_eq!(now.is_running(), has_work, "{names:?}: updates wait");
        }
        summary.unread = Some(1);
        let is_quiet = !needs_you && !now.is_working_or_about_to();
        assert!(!summary.is_unread() || is_quiet, "{names:?}");
        summary.pr = None;
        assert_eq!(summary.now(), now, "{names:?}: a pull request isn't work");
    }
}

#[test]
fn a_pause_says_why_and_whether_your_message_waits_for_it() {
    let paused = |auto_resume, tries_again, cut_off: Option<CutOff>| {
        let summary = from_today(json!({
            "paused_until_ms": 5, "auto_resume": auto_resume, "tries_again": tries_again,
            "cut_off": cut_off,
        }));
        let pause = summary.pause().unwrap();
        let goes_out = summary.your_message_goes_out_at_ms();
        (pause.why, pause.goes_on, goes_out)
    };
    let cut_off = Some(CutOff::Meh);
    assert_eq!(paused(true, false, None), (PausedBy::Limit, true, Some(5)));
    assert_eq!(paused(false, false, None), (PausedBy::Limit, false, None));
    let without = PausedBy::LimitWithoutATime;
    assert_eq!(paused(true, true, None), (without, true, None));
    assert_eq!(paused(true, false, cut_off), (PausedBy::CutOff, true, None));
    assert_eq!(
        paused(false, true, cut_off),
        (PausedBy::CutOff, false, None)
    );
}

#[test]
fn an_older_mehd_and_an_older_app_say_it_with_the_same_fields() {
    let old = from_today(json!({"running": true, "due": true}));
    assert_eq!(old.now().doing, Doing::Working(Work::Turn));
    let due = from_today(json!({"due": true}));
    assert_eq!(due.now().doing, Doing::Starting);

    let new = with(&[DUE, WAITS, PLANS, FAILED, BLOCKED, LIMIT]);
    let sent = serde_json::to_value(&new).unwrap();
    for (name, value) in [
        ("running", json!(true)),
        ("due", json!(true)),
        ("blocked", json!(true)),
        ("failed", json!(true)),
        ("auto_resume", json!(true)),
        ("paused_until_ms", json!(5)),
    ] {
        assert_eq!(sent[name], value, "{name}");
    }
    assert_eq!(sent["waits"].as_array().unwrap().len(), 1);
    assert_eq!(sent["wake_ups"].as_array().unwrap().len(), 1);
    assert!(sent.get("now").is_none(), "it's worked out, never sent");
    let back: Summary = serde_json::from_value(sent).unwrap();
    assert_eq!(back, new);
}

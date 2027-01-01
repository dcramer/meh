use super::*;
use crate::{
    event::{
        Archived, Awaited, BackgroundTask, Checks, CutOff, Event, EventKind, ModelChoice, PrState,
        PrStatus, PullRequest, Wait,
    },
    id::{ProfileId, QuestionId, WaitId},
};
use State::{Failed, Later as GoesOn, NeedsYou, Quiet, Unread, Working};

fn idle() -> Summary {
    let kind = EventKind::Created {
        title: "t".into(),
        profile: ProfileId::made_at(1),
        choice: ModelChoice {
            model: "m".into(),
            effort: None,
        },
        parent: None,
        is_sandboxed: false,
    };
    let (seq, at_ms) = (1, 0);
    Summary::start(&Event { seq, at_ms, kind }).unwrap()
}

fn has_pr(it: &mut Summary, state: PrState, checks: Checks) {
    it.pr = Some(PullRequest {
        node: String::new(),
        title: String::new(),
        number: 1,
        url: String::new(),
        state,
        checks,
        changes_requested: false,
        status: PrStatus::of(state, checks, false),
    });
}

type Change = fn(&mut Summary);

const RUNS: Change = |it| it.running = true;
const BLOCKED: Change = |it| (it.running, it.blocked) = (true, true);
const TASK: Change = |it| {
    it.background = vec![BackgroundTask {
        id: "b".into(),
        subject: String::new(),
        since_ms: None,
        is_left: false,
        helper: None,
    }];
};
const DUE: Change = |it| it.due = true;
const WAITS: Change = |it| {
    it.waits = vec![Wait {
        id: WaitId::made_at(1),
        what: Awaited::Time,
        text: String::new(),
        until_ms: 9,
        has_deadline: false,
        is_automatic: false,
        auto_track: Default::default(),
    }];
};
const LIMIT: Change = |it| (it.paused_until_ms, it.auto_resume) = (Some(5), true);
const STAYS_PAUSED: Change = |it| it.paused_until_ms = Some(5);
const CUT_OFF: Change = |it| {
    (it.paused_until_ms, it.auto_resume) = (Some(5), true);
    it.cut_off = Some(CutOff::Meh);
};
const FAILED: Change = |it| it.failed = true;
const UNREAD: Change = |it| it.unread = Some(1);
const ASKS: Change = |it| it.question = Some(QuestionId::made_at(1));
const SIGNED_OUT: Change = |it| it.sign_in = Some(String::new());
const ARCHIVED: Change = |it| it.archived = Some(Archived::ByHand);
const MERGED: Change = |it| has_pr(it, PrState::Merged, Checks::Passing);
const CHECKS_FAIL: Change = |it| has_pr(it, PrState::Open, Checks::Failing);
const OUT_OF_TURNS: Change = |it| it.waits_for_you = Some(WaitsForYou::OutOfTurns);
const YOU_STOPPED_IT: Change = |it| it.waits_for_you = Some(WaitsForYou::YouStoppedIt);

const HERE: OnItsDevice = OnItsDevice {
    is_in_line: false,
    is_away: false,
    has_left_something: false,
};
const IN_LINE: OnItsDevice = OnItsDevice {
    is_in_line: true,
    ..HERE
};
const AWAY: OnItsDevice = OnItsDevice {
    is_away: true,
    ..HERE
};

fn status(there: OnItsDevice, changes: &[Change]) -> Status {
    let mut summary = idle();
    changes.iter().for_each(|change| change(&mut summary));
    Status::of(&summary, there)
}

type Row = (&'static [Change], State, Does, Went);

#[test]
fn what_a_thread_does_and_whether_its_for_you() {
    let table: &[Row] = &[
        (&[], Quiet, Does::Nothing, Went::Fine),
        (&[UNREAD], Unread, Does::Nothing, Went::Fine),
        (&[FAILED], Quiet, Does::Nothing, Went::Failed),
        (&[FAILED, UNREAD], Failed, Does::Nothing, Went::Failed),
        (&[CHECKS_FAIL], Quiet, Does::Nothing, Went::NeedsAFix),
        (
            &[CHECKS_FAIL, UNREAD],
            Unread,
            Does::Nothing,
            Went::NeedsAFix,
        ),
        (&[MERGED], Quiet, Does::Nothing, Went::Merged),
        (&[RUNS], Working, Does::Turn, Went::Fine),
        (&[RUNS, UNREAD], Working, Does::Turn, Went::Fine),
        (&[TASK], Working, Does::Background, Went::Fine),
        (&[DUE, FAILED, UNREAD], Working, Does::Starting, Went::Fine),
        (&[WAITS], GoesOn, Does::Waits, Went::Fine),
        (&[WAITS, UNREAD], GoesOn, Does::Waits, Went::Fine),
        (&[WAITS, FAILED], Quiet, Does::Waits, Went::Failed),
        (&[WAITS, FAILED, UNREAD], Failed, Does::Waits, Went::Failed),
        (&[LIMIT, UNREAD], GoesOn, Does::Paused, Went::Fine),
        (&[CUT_OFF], GoesOn, Does::CutOff, Went::Fine),
        (&[ARCHIVED, RUNS], Quiet, Does::Archived, Went::Fine),
        (
            &[ARCHIVED, FAILED, UNREAD],
            Quiet,
            Does::Archived,
            Went::Fine,
        ),
        (
            &[ARCHIVED, CHECKS_FAIL, UNREAD],
            Quiet,
            Does::Archived,
            Went::Fine,
        ),
        (
            &[ARCHIVED, MERGED, FAILED],
            Quiet,
            Does::Archived,
            Went::Merged,
        ),
        (&[ASKS], NeedsYou, Does::Nothing, Went::Fine),
        (&[RUNS, ASKS], NeedsYou, Does::Turn, Went::Fine),
        (&[BLOCKED, ASKS], NeedsYou, Does::HeldUp, Went::Fine),
    ];
    for (at, (changes, is, does, went)) in table.iter().enumerate() {
        let status = status(HERE, changes);
        let found = (status.is, status.does, status.went);
        assert_eq!(found, (*is, *does, *went), "row {at}");
    }
}

#[test]
fn what_waits_in_line_goes_on_later_whatever_it_did_before() {
    for before in [DUE, FAILED, UNREAD, TASK, WAITS, MERGED] {
        let status = status(IN_LINE, &[before]);
        assert_eq!((status.is, status.does), (GoesOn, Does::InLine));
        assert!(!status.is_unread && status.went != Went::Failed && status.can_stop);
    }
    let does = |changes: &[Change]| status(IN_LINE, changes).does;
    assert_eq!(does(&[RUNS]), Does::Turn);
    assert_eq!(does(&[LIMIT, DUE]), Does::Paused);
    assert_eq!(does(&[TASK, SIGNED_OUT]), Does::Background);
    assert_eq!(status(IN_LINE, &[ASKS, DUE]).is, NeedsYou);
}

#[test]
fn a_thread_held_until_you_write_needs_you_even_once_you_read_it() {
    for changes in [vec![OUT_OF_TURNS], vec![OUT_OF_TURNS, UNREAD]] {
        let status = status(HERE, &changes);
        assert_eq!((status.is, status.needs), (NeedsYou, Some(Needs::Message)));
        assert!(status.needs_since_ms.is_some() && !status.is_unread);
        assert!(status.is_over(), "what it did is there to take");
    }
    let stopped = status(HERE, &[YOU_STOPPED_IT]);
    assert_eq!((stopped.is, stopped.needs), (Quiet, None), "you know");
    assert_eq!(stopped.held, Some(WaitsForYou::YouStoppedIt));
    assert_eq!(status(HERE, &[OUT_OF_TURNS, ARCHIVED]).is, Quiet);
}

#[test]
fn what_runs_on_a_device_thats_gone_is_later_and_cant_be_stopped() {
    for change in [RUNS, DUE, TASK] {
        let (here, away) = (status(HERE, &[change]), status(AWAY, &[change]));
        assert!(here.is == Working && here.moves() && here.can_stop && !here.is_away);
        assert!(away.is == GoesOn && away.is_away && !away.can_stop && !away.moves());
        assert_eq!(away.does, here.does);
    }
    assert!(!status(AWAY, &[UNREAD]).is_away, "that's as true as before");
}

#[test]
fn working_always_moves_and_older_away_statuses_map_to_later() {
    for change in [RUNS, DUE, TASK] {
        let here = status(HERE, &[change]);
        assert_eq!(here.is, Working);
        assert!(here.moves());
    }
    let blocked = status(HERE, &[BLOCKED]);
    assert_eq!(blocked.is, GoesOn);
    assert!(!blocked.moves());

    let old_away: Status = serde_json::from_value(serde_json::json!({
        "is": "working", "does": "turn", "is_away": true,
    }))
    .unwrap();
    assert_eq!(old_away.state(), GoesOn);
    assert!(!old_away.moves());

    let old_held_up: Status = serde_json::from_value(serde_json::json!({
        "is": "working", "does": "held_up",
    }))
    .unwrap();
    assert_eq!(old_held_up.state(), GoesOn);
    assert!(!old_held_up.moves());

    let old_background: Status = serde_json::from_value(serde_json::json!({
        "is": "working", "does": "background",
    }))
    .unwrap();
    assert_eq!(old_background.state(), Working);
    assert!(old_background.moves());

    let future_working: Status = serde_json::from_value(serde_json::json!({
        "is": "working", "does": "something_new",
    }))
    .unwrap();
    assert_eq!(future_working.state(), Working);
    assert!(future_working.moves());

    let asks_in_background = status(HERE, &[TASK, ASKS]);
    assert_eq!(asks_in_background.is, NeedsYou);
    assert!(asks_in_background.moves());
    assert!(!status(AWAY, &[TASK, ASKS]).moves());
}

#[test]
fn a_turn_that_carries_on_at_once_still_blocks_a_move() {
    let mut summary = idle();
    summary.due = true;
    summary.goes_on = true;
    let its = Status::of(&summary, HERE);
    assert!(its.is_running, "status counts it as running");
    assert!(!summary.now().is_running(), "its turn has not begun");
    assert!(summary.blocks_move(), "but a move must wait for it");
}

#[test]
fn a_thread_that_left_something_running_can_be_stopped_but_isnt_at_work() {
    let left = OnItsDevice {
        has_left_something: true,
        ..HERE
    };
    for changes in [vec![], vec![UNREAD], vec![WAITS], vec![RUNS]] {
        let (with, without) = (status(left, &changes), status(HERE, &changes));
        assert!(with.can_stop);
        let same = Status {
            can_stop: without.can_stop,
            ..with
        };
        assert_eq!(same, without);
    }
    let codex_left: Change = |it| {
        it.background = vec![BackgroundTask {
            id: "c1".into(),
            subject: "npm run dev".into(),
            since_ms: None,
            is_left: true,
            helper: None,
        }];
    };
    let mut left_summary = idle();
    codex_left(&mut left_summary);
    assert!(left_summary.blocks_move());
    let its = status(HERE, &[codex_left]);
    assert!(its.can_stop && !its.is_running);
    assert!(!status(left, &[ARCHIVED]).can_stop);
    let away = OnItsDevice {
        is_away: true,
        ..left
    };
    assert!(!status(away, &[]).can_stop);
}

#[test]
fn a_thread_thats_only_here_yet_cant_be_stopped() {
    let mut summary = idle();
    (summary.seq, summary.due) = (0, true);
    let status = Status::of(&summary, HERE);
    assert!(status.moves() && !status.can_stop);
}

#[test]
fn it_says_when_it_goes_on_only_if_it_does() {
    let when = |changes: &[Change]| {
        let status = status(HERE, changes);
        (status.goes_on_ms, status.your_message_goes_out_ms)
    };
    assert_eq!(when(&[LIMIT]), (Some(5), Some(5)));
    assert_eq!(when(&[CUT_OFF]), (Some(5), None));
    assert_eq!(when(&[STAYS_PAUSED]), (None, None));
    assert_eq!(when(&[WAITS]), (Some(9), None));
}

#[test]
fn a_status_from_a_newer_gateway_can_be_read() {
    let sent = serde_json::json!({
        "is": "dreams", "does": "juggles", "went": "sideways", "needs": "a hug", "since": 1,
    });
    let read: Status = serde_json::from_value(sent).unwrap();
    let expected = Status {
        needs: Some(Needs::Message),
        ..Status::default()
    };
    assert_eq!(read, expected);
}

type Asks = (
    &'static [Change],
    AsksPermission,
    State,
    Does,
    Option<Needs>,
);

#[test]
fn a_thread_that_asks_for_permission_needs_you_until_you_said_yes() {
    let waiting = AsksPermission::Waiting { since_ms: 7 };
    let table: &[Asks] = &[
        (&[], waiting, NeedsYou, Does::Waits, Some(Needs::Answer)),
        (
            &[UNREAD],
            waiting,
            NeedsYou,
            Does::Waits,
            Some(Needs::Answer),
        ),
        (&[RUNS], waiting, NeedsYou, Does::Turn, Some(Needs::Answer)),
        (
            &[SIGNED_OUT],
            waiting,
            NeedsYou,
            Does::Waits,
            Some(Needs::SignIn),
        ),
        (&[ARCHIVED], waiting, Quiet, Does::Archived, None),
        (&[], AsksPermission::Answered, GoesOn, Does::Waits, None),
        (
            &[UNREAD],
            AsksPermission::Answered,
            GoesOn,
            Does::Waits,
            None,
        ),
        (&[RUNS], AsksPermission::Answered, Working, Does::Turn, None),
    ];
    for (changes, asks, is, does, needs) in table {
        let status = status(HERE, changes).asks_permission(*asks);
        assert_eq!((status.is, status.does, status.needs), (*is, *does, *needs));
        assert!(!status.is_unread || *is == Quiet);
        let since = needs.is_some().then_some(7);
        if *needs != Some(Needs::SignIn) {
            assert_eq!(status.needs_since_ms, since);
        }
    }
}

#[test]
fn subthreads_are_never_unread_even_with_stale_unread_markers() {
    let mut summary = idle();
    summary.parent = Some(crate::id::ThreadId::made_at(9));
    summary.unread = Some(4);
    let quiet = Status::of(&summary, HERE);
    assert_eq!((quiet.is, quiet.is_unread), (Quiet, false));

    summary.failed = true;
    let failed = Status::of(&summary, HERE);
    assert_eq!(
        (failed.is, failed.went, failed.is_unread),
        (Quiet, Went::Failed, false)
    );
}

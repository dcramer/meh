use super::{
    Account::{self, SignedOut as NobodySignedIn, Unknown},
    DeliveryState::{Asked, Heard, InDoubt, Unread},
    ItemKind,
    NextStep::{self, AskItsSession, AskToSignIn, EndTurn, LineUp, Rest, Wait},
    PendingOutcome, QueuedItem,
    RunnerState::{
        self, Archived, InLine, Paused, Prepared, Preparing, Resting, SignedOut, Stopping,
    },
    ThreadInput, coming, decide,
};
use WaitsForYou::{CutOff, Failed, NoRoom, OutOfTurns, YouStoppedIt};
use meh_proto::thread::WaitsForYou;

const LISTENING: RunnerState = RunnerState::Working { takes_more: true };
const BUSY: RunnerState = RunnerState::Working { takes_more: false };
const STARTING: RunnerState = RunnerState::Starting { in_a_turn: false };
const STARTING_IN_A_TURN: RunnerState = RunnerState::Starting { in_a_turn: true };
const REASONS: [WaitsForYou; 9] = [
    YouStoppedIt,
    WaitsForYou::AThreadStoppedIt,
    Failed,
    CutOff,
    NoRoom,
    WaitsForYou::Archived,
    OutOfTurns,
    WaitsForYou::AgentOff,
    WaitsForYou::Unknown,
];

fn with<const N: usize>(items: [QueuedItem; N]) -> ThreadInput {
    ThreadInput {
        state: Resting,
        is_behind: false,
        told: Heard,
        waiting: items.into(),
        waits_for_you: None,
        interrupts: false,
        next_turn_is_free: false,
        goes_on_for_its_goal: false,
        has_session: true,
        has_place: true,
        account: Account::Ready,
        is_agent_off: false,
        asks_a_person: false,
    }
}

fn item(id: &str, what: ItemKind, starts: bool) -> QueuedItem {
    let id = id.to_owned();
    QueuedItem { id, what, starts }
}

fn yours() -> QueuedItem {
    let from_a_person = true;
    item("yours", ItemKind::Message { from_a_person }, true)
}

fn a_threads() -> QueuedItem {
    let from_a_person = false;
    item("a thread's", ItemKind::Message { from_a_person }, true)
}

fn answer() -> QueuedItem {
    item(
        "answer",
        ItemKind::Answer {
            from_a_person: true,
        },
        true,
    )
}

fn a_threads_answer() -> QueuedItem {
    let from_a_person = false;
    item(
        "a thread's answer",
        ItemKind::Answer { from_a_person },
        true,
    )
}

fn ended_wait() -> QueuedItem {
    item("ended wait", ItemKind::News, true)
}

fn note() -> QueuedItem {
    item("note", ItemKind::News, false)
}

fn go_on() -> QueuedItem {
    item("go on", ItemKind::GoOn, true)
}

fn lost(starts: bool) -> QueuedItem {
    item("lost", ItemKind::Lost, starts)
}

fn past() -> QueuedItem {
    item("past", ItemKind::Past, false)
}

fn subthread(is_shown: bool, is_awaited: bool) -> QueuedItem {
    let what = ItemKind::Subthread {
        is_shown,
        is_awaited,
    };
    item("subthread", what, false)
}

fn starts<const N: usize>(items: [&str; N], counts: bool, for_its_goal: bool) -> NextStep {
    NextStep::Start {
        items: items.map(str::to_owned).into(),
        counts,
        for_its_goal,
    }
}

fn start<const N: usize>(items: [&str; N]) -> NextStep {
    starts(items, false, false)
}

fn start_counted<const N: usize>(items: [&str; N]) -> NextStep {
    starts(items, true, false)
}

fn steer<const N: usize>(items: [&str; N]) -> NextStep {
    let items = items.map(str::to_owned).into();
    NextStep::Steer { items }
}

fn check<const N: usize>(cases: [(&str, ThreadInput, NextStep); N]) {
    for (case, thread, expected) in cases {
        assert_eq!(decide(&thread), expected, "{case}: {thread:?}");
    }
}

#[test]
#[rustfmt::skip]
fn what_waits_starts_a_turn_or_goes_along() {
    check([
        ("nothing waits", with([]), Rest),
        ("your message", with([yours()]), start(["yours"])),
        ("your answer", with([answer()]), start(["answer"])),
        ("a wait is over", with([ended_wait()]), start_counted(["ended wait"])),
        ("a thread wrote", with([a_threads()]), start_counted(["a thread's"])),
        ("a thread answered", with([a_threads_answer()]), start_counted(["a thread's answer"])),
        ("a new thread's first message isn't counted", ThreadInput { has_session: false, ..with([a_threads()]) }, start(["a thread's"])),
        ("news in a new session is", ThreadInput { has_session: false, ..with([ended_wait()]) }, start_counted(["ended wait"])),
        ("one from you makes it yours", with([a_threads(), yours()]), start(["a thread's", "yours"])),
        ("it carries on", ThreadInput { next_turn_is_free: true, ..with([go_on()]) }, start(["go on"])),
        ("notes only go along", with([note()]), Rest),
        ("with your message", with([note(), yours()]), start(["note", "yours"])),
        ("news of a subthread only goes along", with([subthread(true, false)]), Rest),
        ("with your message", with([subthread(true, false), yours()]), start(["subthread", "yours"])),
        ("unless a wait covers it", with([subthread(true, true), yours()]), start(["yours"])),
        ("or it isn't in the log yet", with([subthread(false, false), yours()]), start(["yours"])),
        ("the past goes with its own session only", with([past(), yours()]), start(["yours"])),
        ("background work is gone, and it goes on", with([lost(true)]), start_counted(["lost"])),
        ("background work is gone, and it doesn't", with([lost(false)]), Rest),
    ]);
}

#[test]
#[rustfmt::skip]
fn a_turn_needs_a_place_and_an_account() {
    check([
        ("no place yet", ThreadInput { has_place: false, ..with([yours()]) }, LineUp),
        ("in line", ThreadInput { state: InLine, has_place: false, ..with([yours()]) }, Wait),
        ("in line for what you took back", ThreadInput { state: InLine, has_place: false, ..with([]) }, Rest),
        ("in line and stopped", ThreadInput { state: InLine, has_place: false, waits_for_you: Some(YouStoppedIt), ..with([yours()]) }, Rest),
        ("nobody knows its account yet", ThreadInput { account: Unknown, has_place: false, ..with([yours()]) }, Wait),
        ("signed out shows when it starts", ThreadInput { account: NobodySignedIn, ..with([yours()]) }, start(["yours"])),
        ("its turn ended at a limit", ThreadInput { state: Paused, ..with([yours()]) }, Rest),
        ("its turn ended signed out", ThreadInput { state: SignedOut, ..with([yours()]) }, Rest),
        ("its turn ended archived", ThreadInput { state: Archived, ..with([yours()]) }, Rest),
    ]);
}

#[test]
#[rustfmt::skip]
fn a_running_agent_hears_what_it_can_mid_turn() {
    check([
        ("your message", ThreadInput { state: LISTENING, ..with([yours()]) }, steer(["yours"])),
        ("notes go along", ThreadInput { state: LISTENING, ..with([note(), yours()]) }, steer(["note", "yours"])),
        ("notes don't go by themselves", ThreadInput { state: LISTENING, ..with([note()]) }, Wait),
        ("news of a subthread does", ThreadInput { state: LISTENING, ..with([subthread(true, false)]) }, steer(["subthread"])),
        ("unless a wait covers it", ThreadInput { state: LISTENING, ..with([subthread(true, true)]) }, Wait),
        ("nothing waits", ThreadInput { state: LISTENING, ..with([]) }, Wait),
        ("not between two steps", ThreadInput { state: BUSY, ..with([yours()]) }, Wait),
        ("it's stopping", ThreadInput { state: Stopping, ..with([yours()]) }, Wait),
        ("it began by itself while held", ThreadInput { state: LISTENING, waits_for_you: Some(YouStoppedIt), ..with([ended_wait()]) }, Wait),
        ("it didn't read the last one yet", ThreadInput { state: LISTENING, told: Unread, ..with([yours()]) }, Wait),
    ]);
}

#[test]
#[rustfmt::skip]
fn an_agent_is_interrupted_only_for_something_to_go_on_with() {
    let interrupts = |state, told, items: Vec<QueuedItem>| ThreadInput { state, told, interrupts: true, waiting: items, ..with([]) };
    check([
        ("in the middle of a step", interrupts(BUSY, Heard, vec![yours()]), NextStep::Interrupt),
        ("between two steps", interrupts(LISTENING, Heard, vec![yours()]), NextStep::Interrupt),
        ("it didn't read the last one yet", interrupts(BUSY, Unread, vec![]), NextStep::Interrupt),
        ("only a note waits", interrupts(BUSY, Heard, vec![note()]), Wait),
        ("nothing waits", interrupts(BUSY, Heard, vec![]), Wait),
        ("it's interrupted already", interrupts(RunnerState::Interrupting, Unread, vec![yours()]), Wait),
        ("it's stopping", interrupts(Stopping, Heard, vec![yours()]), Wait),
        ("it's held", ThreadInput { waits_for_you: Some(YouStoppedIt), ..interrupts(BUSY, Unread, vec![yours()]) }, Wait),
        ("its agent is off", ThreadInput { is_agent_off: true, ..interrupts(BUSY, Unread, vec![yours()]) }, Wait),
        ("its turn is over", interrupts(Resting, Heard, vec![yours()]), start(["yours"])),
    ]);
}

#[test]
#[rustfmt::skip]
fn a_thread_gets_ready_before_it_starts() {
    check([
        ("setup runs", ThreadInput { state: Preparing, has_place: false, ..with([yours()]) }, Wait),
        ("setup runs for what you took back", ThreadInput { state: Preparing, ..with([]) }, Wait),
        ("setup is done", ThreadInput { state: Prepared, ..with([yours()]) }, start(["yours"])),
        ("setup is done for what you took back", ThreadInput { state: Prepared, ..with([note()]) }, EndTurn),
        ("setup is done and it's held", ThreadInput { state: Prepared, waits_for_you: Some(Failed), ..with([yours()]) }, EndTurn),
        ("its agent starts", ThreadInput { state: STARTING, ..with([yours()]) }, Wait),
        ("its agent starts for a thread", ThreadInput { state: STARTING, ..with([a_threads()]) }, Wait),
        ("its agent starts for what you took back", ThreadInput { state: STARTING, ..with([note()]) }, Rest),
        ("its agent starts and it's held", ThreadInput { state: STARTING, waits_for_you: Some(YouStoppedIt), ..with([yours()]) }, Rest),
        ("its agent starts after setup", ThreadInput { state: STARTING_IN_A_TURN, ..with([yours()]) }, Wait),
        ("its agent starts after setup for what you took back", ThreadInput { state: STARTING_IN_A_TURN, ..with([]) }, EndTurn),
    ]);
}

#[test]
#[rustfmt::skip]
fn a_held_thread_only_goes_on_with_its_own_turn() {
    for why in REASONS {
        let held = |thread: ThreadInput| ThreadInput { waits_for_you: Some(why), ..thread };
        let free = |thread: ThreadInput| ThreadInput { next_turn_is_free: true, ..held(thread) };
        check([
            ("everything waits", held(with([yours(), a_threads(), answer(), ended_wait()])), Rest),
            ("also what's cut off", held(with([go_on()])), Rest),
            ("a turn it began by itself", free(with([yours(), note(), lost(true), go_on()])), start(["lost", "go on"])),
            ("which has nothing to go on with", free(with([ended_wait()])), Rest),
        ]);
    }
}

#[test]
#[rustfmt::skip]
fn what_an_agent_may_have_heard_is_settled_first() {
    let doubt = InDoubt { can_be_asked: true };
    let told = |told, items| ThreadInput { told, ..with(items) };
    let signed_out = ThreadInput { account: NobodySignedIn, ..told(doubt, [yours()]) };
    check([
        ("its session is asked", told(doubt, [yours()]), AskItsSession),
        ("while it's paused", ThreadInput { state: Paused, ..told(doubt, [yours()]) }, AskItsSession),
        ("while it's held", ThreadInput { waits_for_you: Some(YouStoppedIt), ..told(doubt, [yours()]) }, AskItsSession),
        ("while it's archived", ThreadInput { state: Archived, ..told(doubt, [yours()]) }, AskItsSession),
        ("nobody knows its account yet", ThreadInput { account: Unknown, ..told(doubt, [yours()]) }, Wait),
        ("nobody is signed in to ask", signed_out.clone(), AskToSignIn),
        ("and it's held", ThreadInput { waits_for_you: Some(Failed), ..signed_out.clone() }, Rest),
        ("and it's paused", ThreadInput { state: Paused, ..signed_out.clone() }, Rest),
        ("and you know", ThreadInput { state: SignedOut, ..signed_out.clone() }, Rest),
        ("and it's archived", ThreadInput { state: Archived, ..signed_out.clone() }, Rest),
        ("there's no session to ask", ThreadInput { told: InDoubt { can_be_asked: false }, ..signed_out }, AskItsSession),
        ("it's being asked", told(Asked, [yours()]), Wait),
        ("its agent is about to read it", told(Unread, [yours()]), Wait),
        ("its agent is about to go on, though it's held", ThreadInput { waits_for_you: Some(YouStoppedIt), ..told(Unread, [yours()]) }, Wait),
        ("it goes on, though it's held", ThreadInput { state: LISTENING, waits_for_you: Some(YouStoppedIt), ..told(Unread, [note()]) }, Wait),
        ("it's told to stop before it reads it", ThreadInput { state: Stopping, waits_for_you: Some(YouStoppedIt), ..told(Unread, [note()]) }, Wait),
        ("it reached a limit before it read it", ThreadInput { state: Paused, ..told(Unread, [yours()]) }, Rest),
    ]);
}

#[test]
#[rustfmt::skip]
fn nothing_happens_before_whats_known_is_written() {
    for state in [Resting, InLine, Prepared, LISTENING, Paused] {
        let thread = ThreadInput { state, is_behind: true, ..with([yours()]) };
        let in_doubt = ThreadInput { told: InDoubt { can_be_asked: true }, ..thread.clone() };
        check([("your message", thread, Wait), ("a doubt", in_doubt, Wait)]);
    }
}

#[test]
fn a_thread_is_about_to_start_only_if_whats_waiting_starts_it() {
    let subthreads = |is_awaited| {
        let is_shown = true;
        let what = ItemKind::Subthread {
            is_shown,
            is_awaited,
        };
        item("subthread", what, true)
    };
    let go_on = || item("go on", ItemKind::GoOn, true);
    for (items, waits_for_you, is_free, expected) in [
        (vec![], None, false, PendingOutcome::Nothing),
        (vec![], Some(Failed), true, PendingOutcome::Nothing),
        (vec![yours()], None, false, PendingOutcome::Starts),
        (
            vec![yours()],
            Some(Failed),
            false,
            PendingOutcome::Held(Failed),
        ),
        (
            vec![yours()],
            Some(Failed),
            true,
            PendingOutcome::Held(Failed),
        ),
        (
            vec![go_on()],
            Some(Failed),
            false,
            PendingOutcome::Held(Failed),
        ),
        (
            vec![go_on(), yours()],
            Some(Failed),
            true,
            PendingOutcome::Starts,
        ),
        (vec![subthreads(true)], None, false, PendingOutcome::Nothing),
        (vec![subthreads(false)], None, false, PendingOutcome::Starts),
        (
            vec![item("past", ItemKind::Past, true)],
            None,
            false,
            PendingOutcome::Nothing,
        ),
    ] {
        assert_eq!(
            coming(&items, waits_for_you, is_free, false, false),
            expected,
            "{items:?} {waits_for_you:?} {is_free}"
        );
        let thread = ThreadInput {
            waiting: items,
            waits_for_you,
            next_turn_is_free: is_free,
            ..with([])
        };
        let does_start = matches!(decide(&thread), NextStep::Start { .. });
        assert_eq!(does_start, expected == PendingOutcome::Starts, "{thread:?}");
    }
}

#[test]
fn nothing_starts_or_goes_on_while_its_agent_is_off() {
    let off = |thread: ThreadInput| ThreadInput {
        is_agent_off: true,
        ..thread
    };
    let held = |id: &str| NextStep::Hold {
        why: WaitsForYou::AgentOff,
        items: vec![id.to_owned()],
    };
    check([
        ("your message", off(with([yours()])), held("yours")),
        ("an answer", off(with([answer()])), held("answer")),
        ("a turn cut off", off(with([go_on()])), held("go on")),
        ("nothing", off(with([])), Rest),
        (
            "a turn that's about to begin",
            ThreadInput {
                state: RunnerState::Prepared,
                ..off(with([yours()]))
            },
            Wait,
        ),
    ]);
    let listens = ThreadInput {
        state: LISTENING,
        ..with([yours()])
    };
    assert_eq!(decide(&off(listens)), Wait);
}

#[test]
fn a_goal_starts_a_turn_only_when_nothing_else_does() {
    let goal = |thread: ThreadInput| ThreadInput {
        goes_on_for_its_goal: true,
        ..thread
    };
    let in_state = |state, thread: ThreadInput| ThreadInput { state, ..thread };
    let told = || item("told", ItemKind::Goal, false);
    check([
        ("nothing else", goal(with([])), starts([], true, true)),
        (
            "news that starts nothing",
            goal(with([note()])),
            starts(["note"], true, true),
        ),
        ("your message", goal(with([yours()])), start(["yours"])),
        (
            "no place yet",
            ThreadInput {
                has_place: false,
                ..goal(with([]))
            },
            LineUp,
        ),
        ("it was cleared in line", in_state(InLine, with([])), Rest),
        (
            "it was cleared as its turn began",
            in_state(STARTING_IN_A_TURN, with([])),
            EndTurn,
        ),
        (
            "you stopped it",
            ThreadInput {
                waits_for_you: Some(YouStoppedIt),
                ..goal(with([]))
            },
            Rest,
        ),
        (
            "a turn that runs",
            in_state(LISTENING, goal(with([]))),
            Wait,
        ),
        (
            "news of the goal mid-turn",
            in_state(LISTENING, with([told()])),
            steer(["told"]),
        ),
        ("news of the goal at rest", with([told()]), Rest),
    ]);
}

#[test]
fn only_auto_wait_holds_while_asking_a_person() {
    let auto_wait = || item("auto wait", ItemKind::AutoWait, true);
    let asking = |items: Vec<QueuedItem>| ThreadInput {
        asks_a_person: true,
        waiting: items,
        ..with([])
    };
    check([
        (
            "auto wait holds while asking",
            asking(vec![auto_wait()]),
            Rest,
        ),
        (
            "explicit wait still wakes while asking",
            asking(vec![ended_wait()]),
            start_counted(["ended wait"]),
        ),
        (
            "explicit wait does not pull in held auto wait while asking",
            asking(vec![auto_wait(), ended_wait()]),
            start_counted(["ended wait"]),
        ),
        (
            "other thread message still wakes while asking",
            asking(vec![a_threads()]),
            start_counted(["a thread's"]),
        ),
        (
            "auto wait does not steer mid-turn while asking",
            ThreadInput {
                state: LISTENING,
                ..asking(vec![auto_wait()])
            },
            Wait,
        ),
        (
            "person message delivers held auto wait together",
            asking(vec![auto_wait(), yours()]),
            start(["auto wait", "yours"]),
        ),
        (
            "person answer delivers held auto wait together",
            asking(vec![auto_wait(), answer()]),
            start(["auto wait", "answer"]),
        ),
    ]);
    assert_eq!(
        coming(&[auto_wait()], None, false, false, true),
        PendingOutcome::Nothing
    );
    assert_eq!(
        coming(&[ended_wait()], None, false, false, true),
        PendingOutcome::Starts
    );
    assert_eq!(
        coming(&[a_threads()], None, false, false, true),
        PendingOutcome::Starts
    );
    assert_eq!(
        coming(&[auto_wait(), yours()], None, false, false, true),
        PendingOutcome::Starts
    );
}

#[test]
fn an_event_wakes_only_a_thread_thats_free() {
    let event = || item("event", ItemKind::Event, true);
    let held_event = || item("event", ItemKind::Event, false);
    let in_state = |state, thread| ThreadInput { state, ..thread };
    check([
        ("it rests", with([event()]), start_counted(["event"])),
        ("it may not wake now", with([held_event()]), Rest),
        (
            "it works, and would take more",
            in_state(LISTENING, with([event()])),
            Wait,
        ),
        (
            "other news goes mid-turn without it",
            in_state(LISTENING, with([event(), ended_wait()])),
            steer(["ended wait"]),
        ),
        (
            "it asks a person",
            ThreadInput {
                asks_a_person: true,
                ..with([event()])
            },
            Rest,
        ),
        ("it's paused", in_state(Paused, with([event()])), Rest),
        (
            "you stopped it",
            ThreadInput {
                waits_for_you: Some(YouStoppedIt),
                ..with([event()])
            },
            Rest,
        ),
        (
            "its agent is off",
            ThreadInput {
                is_agent_off: true,
                ..with([event()])
            },
            Rest,
        ),
        (
            "your message takes it along",
            with([held_event(), yours()]),
            start(["event", "yours"]),
        ),
    ]);
    assert_eq!(
        coming(&[event()], Some(YouStoppedIt), false, false, false),
        PendingOutcome::Nothing
    );
}

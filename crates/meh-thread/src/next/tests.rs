use super::{
    Account::{self, SignedOut as NobodySignedIn, Unknown},
    Coming, Item,
    Next::{self, AskItsSession, AskToSignIn, EndTurn, LineUp, Rest, Wait},
    State::{self, Archived, InLine, Paused, Prepared, Preparing, Resting, SignedOut, Stopping},
    Thread,
    Told::{Asked, Heard, InDoubt, Unread},
    What, coming, next,
};
use WaitsForYou::{CutOff, Failed, NoRoom, OutOfTurns, YouStoppedIt};
use meh_proto::thread::WaitsForYou;

const LISTENING: State = State::Working { takes_more: true };
const BUSY: State = State::Working { takes_more: false };
const STARTING: State = State::Starting { in_a_turn: false };
const STARTING_IN_A_TURN: State = State::Starting { in_a_turn: true };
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

fn with<const N: usize>(items: [Item; N]) -> Thread {
    Thread {
        state: Resting,
        is_behind: false,
        told: Heard,
        waiting: items.into(),
        waits_for_you: None,
        interrupts: false,
        next_turn_is_free: false,
        is_out_of_turns: false,
        has_planned: false,
        runs_something: false,
        has_session: true,
        has_place: true,
        account: Account::Ready,
        is_agent_off: false,
    }
}

fn item(id: &str, what: What, starts: bool) -> Item {
    let id = id.to_owned();
    Item { id, what, starts }
}

fn yours() -> Item {
    let from_a_person = true;
    item("yours", What::Message { from_a_person }, true)
}

fn a_threads() -> Item {
    let from_a_person = false;
    item("a thread's", What::Message { from_a_person }, true)
}

fn answer() -> Item {
    item(
        "answer",
        What::Answer {
            from_a_person: true,
        },
        true,
    )
}

fn a_threads_answer() -> Item {
    let from_a_person = false;
    item("a thread's answer", What::Answer { from_a_person }, true)
}

fn ended_wait() -> Item {
    item("ended wait", What::News, true)
}

fn note() -> Item {
    item("note", What::News, false)
}

fn go_on() -> Item {
    item("go on", What::GoOn, true)
}

fn lost(starts: bool) -> Item {
    item("lost", What::Lost, starts)
}

fn past() -> Item {
    item("past", What::Past, false)
}

fn subthread(is_shown: bool, is_awaited: bool) -> Item {
    let what = What::Subthread {
        is_shown,
        is_awaited,
    };
    item("subthread", what, false)
}

fn start<const N: usize>(items: [&str; N]) -> Next {
    let (items, counts) = (items.map(str::to_owned).into(), false);
    Next::Start { items, counts }
}

fn start_counted<const N: usize>(items: [&str; N]) -> Next {
    let (items, counts) = (items.map(str::to_owned).into(), true);
    Next::Start { items, counts }
}

fn steer<const N: usize>(items: [&str; N]) -> Next {
    let items = items.map(str::to_owned).into();
    Next::Steer { items }
}

fn hold<const N: usize>(items: [&str; N]) -> Next {
    let (why, items) = (OutOfTurns, items.map(str::to_owned).into());
    Next::Hold { why, items }
}

fn check<const N: usize>(cases: [(&str, Thread, Next); N]) {
    for (case, thread, expected) in cases {
        assert_eq!(next(&thread), expected, "{case}: {thread:?}");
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
        ("a new thread's first message isn't counted", Thread { has_session: false, ..with([a_threads()]) }, start(["a thread's"])),
        ("news in a new session is", Thread { has_session: false, ..with([ended_wait()]) }, start_counted(["ended wait"])),
        ("one from you makes it yours", with([a_threads(), yours()]), start(["a thread's", "yours"])),
        ("it carries on", Thread { next_turn_is_free: true, ..with([go_on()]) }, start(["go on"])),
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
        ("no place yet", Thread { has_place: false, ..with([yours()]) }, LineUp),
        ("in line", Thread { state: InLine, has_place: false, ..with([yours()]) }, Wait),
        ("in line for what you took back", Thread { state: InLine, has_place: false, ..with([]) }, Rest),
        ("in line and stopped", Thread { state: InLine, has_place: false, waits_for_you: Some(YouStoppedIt), ..with([yours()]) }, Rest),
        ("nobody knows its account yet", Thread { account: Unknown, has_place: false, ..with([yours()]) }, Wait),
        ("signed out shows when it starts", Thread { account: NobodySignedIn, ..with([yours()]) }, start(["yours"])),
        ("its turn ended and something waits", with([a_threads()]), start_counted(["a thread's"])),
        ("its turn ended and nothing starts", with([note()]), Rest),
        ("its turn ended and it's stopped", Thread { waits_for_you: Some(YouStoppedIt), ..with([ended_wait()]) }, Rest),
        ("its turn ended and it's out of turns", Thread { is_out_of_turns: true, ..with([ended_wait()]) }, hold(["ended wait"])),
        ("its turn ended at a limit", Thread { state: Paused, ..with([yours()]) }, Rest),
        ("its turn ended signed out", Thread { state: SignedOut, ..with([yours()]) }, Rest),
        ("its turn ended archived", Thread { state: Archived, ..with([yours()]) }, Rest),
    ]);
}

#[test]
#[rustfmt::skip]
fn turns_without_a_person_end() {
    check([
        ("one is left", with([ended_wait()]), start_counted(["ended wait"])),
        ("none for news", Thread { is_out_of_turns: true, ..with([ended_wait(), note()]) }, hold(["ended wait", "note"])),
        ("none for a thread's answer", Thread { is_out_of_turns: true, ..with([a_threads_answer()]) }, hold(["a thread's answer"])),
        ("none for a thread", Thread { is_out_of_turns: true, has_place: false, ..with([a_threads()]) }, hold(["a thread's"])),
        ("in line", Thread { is_out_of_turns: true, state: InLine, ..with([a_threads()]) }, hold(["a thread's"])),
        ("nothing starts", Thread { is_out_of_turns: true, ..with([note()]) }, Rest),
        ("its agent planned another", Thread { is_out_of_turns: true, has_planned: true, ..with([]) }, hold([])),
        ("its agent planned another and still runs something", Thread { is_out_of_turns: true, has_planned: true, runs_something: true, ..with([]) }, Rest),
        ("its agent planned another and is at it", Thread { is_out_of_turns: true, has_planned: true, state: LISTENING, ..with([]) }, Wait),
        ("its agent planned another and it waits for you", Thread { is_out_of_turns: true, has_planned: true, waits_for_you: Some(YouStoppedIt), ..with([]) }, Rest),
        ("your message goes", Thread { is_out_of_turns: true, ..with([ended_wait(), yours()]) }, start(["ended wait", "yours"])),
        ("your answer goes", Thread { is_out_of_turns: true, ..with([answer()]) }, start(["answer"])),
        ("the last turn goes on", Thread { is_out_of_turns: true, next_turn_is_free: true, ..with([go_on()]) }, start(["go on"])),
        ("a turn has begun", Thread { is_out_of_turns: true, state: Prepared, ..with([ended_wait()]) }, start_counted(["ended wait"])),
        ("news mid-turn", Thread { is_out_of_turns: true, state: LISTENING, ..with([ended_wait()]) }, steer(["ended wait"])),
    ]);
}

#[test]
#[rustfmt::skip]
fn a_running_agent_hears_what_it_can_mid_turn() {
    check([
        ("your message", Thread { state: LISTENING, ..with([yours()]) }, steer(["yours"])),
        ("notes go along", Thread { state: LISTENING, ..with([note(), yours()]) }, steer(["note", "yours"])),
        ("notes don't go by themselves", Thread { state: LISTENING, ..with([note()]) }, Wait),
        ("news of a subthread does", Thread { state: LISTENING, ..with([subthread(true, false)]) }, steer(["subthread"])),
        ("unless a wait covers it", Thread { state: LISTENING, ..with([subthread(true, true)]) }, Wait),
        ("nothing waits", Thread { state: LISTENING, ..with([]) }, Wait),
        ("not between two steps", Thread { state: BUSY, ..with([yours()]) }, Wait),
        ("it's stopping", Thread { state: Stopping, ..with([yours()]) }, Wait),
        ("it began by itself while held", Thread { state: LISTENING, waits_for_you: Some(YouStoppedIt), ..with([ended_wait()]) }, Wait),
        ("it didn't read the last one yet", Thread { state: LISTENING, told: Unread, ..with([yours()]) }, Wait),
    ]);
}

#[test]
#[rustfmt::skip]
fn an_agent_is_interrupted_only_for_something_to_go_on_with() {
    let interrupts = |state, told, items: Vec<Item>| Thread { state, told, interrupts: true, waiting: items, ..with([]) };
    check([
        ("in the middle of a step", interrupts(BUSY, Heard, vec![yours()]), Next::Interrupt),
        ("between two steps", interrupts(LISTENING, Heard, vec![yours()]), Next::Interrupt),
        ("it didn't read the last one yet", interrupts(BUSY, Unread, vec![]), Next::Interrupt),
        ("only a note waits", interrupts(BUSY, Heard, vec![note()]), Wait),
        ("nothing waits", interrupts(BUSY, Heard, vec![]), Wait),
        ("it's interrupted already", interrupts(State::Interrupting, Unread, vec![yours()]), Wait),
        ("it's stopping", interrupts(Stopping, Heard, vec![yours()]), Wait),
        ("it's held", Thread { waits_for_you: Some(YouStoppedIt), ..interrupts(BUSY, Unread, vec![yours()]) }, Wait),
        ("its agent is off", Thread { is_agent_off: true, ..interrupts(BUSY, Unread, vec![yours()]) }, Wait),
        ("its turn is over", interrupts(Resting, Heard, vec![yours()]), start(["yours"])),
    ]);
}

#[test]
#[rustfmt::skip]
fn a_thread_gets_ready_before_it_starts() {
    check([
        ("setup runs", Thread { state: Preparing, has_place: false, ..with([yours()]) }, Wait),
        ("setup runs for what you took back", Thread { state: Preparing, ..with([]) }, Wait),
        ("setup is done", Thread { state: Prepared, ..with([yours()]) }, start(["yours"])),
        ("setup is done for what you took back", Thread { state: Prepared, ..with([note()]) }, EndTurn),
        ("setup is done and it's held", Thread { state: Prepared, waits_for_you: Some(Failed), ..with([yours()]) }, EndTurn),
        ("its agent starts", Thread { state: STARTING, ..with([yours()]) }, Wait),
        ("its agent starts for a thread", Thread { state: STARTING, ..with([a_threads()]) }, Wait),
        ("its agent starts for what you took back", Thread { state: STARTING, ..with([note()]) }, Rest),
        ("its agent starts and only a thread's is left", Thread { state: STARTING, is_out_of_turns: true, ..with([a_threads()]) }, hold(["a thread's"])),
        ("its agent starts and it's held", Thread { state: STARTING, waits_for_you: Some(YouStoppedIt), ..with([yours()]) }, Rest),
        ("its agent starts after setup", Thread { state: STARTING_IN_A_TURN, ..with([yours()]) }, Wait),
        ("its agent starts after setup for what you took back", Thread { state: STARTING_IN_A_TURN, ..with([]) }, EndTurn),
    ]);
}

#[test]
#[rustfmt::skip]
fn a_held_thread_only_goes_on_with_its_own_turn() {
    for why in REASONS {
        let held = |thread: Thread| Thread { waits_for_you: Some(why), ..thread };
        let free = |thread: Thread| Thread { next_turn_is_free: true, ..held(thread) };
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
    let told = |told, items| Thread { told, ..with(items) };
    let signed_out = Thread { account: NobodySignedIn, ..told(doubt, [yours()]) };
    check([
        ("its session is asked", told(doubt, [yours()]), AskItsSession),
        ("while it's paused", Thread { state: Paused, ..told(doubt, [yours()]) }, AskItsSession),
        ("while it's held", Thread { waits_for_you: Some(YouStoppedIt), ..told(doubt, [yours()]) }, AskItsSession),
        ("while it's archived", Thread { state: Archived, ..told(doubt, [yours()]) }, AskItsSession),
        ("nobody knows its account yet", Thread { account: Unknown, ..told(doubt, [yours()]) }, Wait),
        ("nobody is signed in to ask", signed_out.clone(), AskToSignIn),
        ("and it's held", Thread { waits_for_you: Some(Failed), ..signed_out.clone() }, Rest),
        ("and it's paused", Thread { state: Paused, ..signed_out.clone() }, Rest),
        ("and you know", Thread { state: SignedOut, ..signed_out.clone() }, Rest),
        ("and it's archived", Thread { state: Archived, ..signed_out.clone() }, Rest),
        ("there's no session to ask", Thread { told: InDoubt { can_be_asked: false }, ..signed_out }, AskItsSession),
        ("it's being asked", told(Asked, [yours()]), Wait),
        ("its agent is about to read it", told(Unread, [yours()]), Wait),
        ("its agent is about to go on, though it's held", Thread { waits_for_you: Some(YouStoppedIt), ..told(Unread, [yours()]) }, Wait),
        ("it goes on, though it's held", Thread { state: LISTENING, waits_for_you: Some(YouStoppedIt), ..told(Unread, [note()]) }, Wait),
        ("it's told to stop before it reads it", Thread { state: Stopping, waits_for_you: Some(YouStoppedIt), ..told(Unread, [note()]) }, Wait),
        ("it reached a limit before it read it", Thread { state: Paused, ..told(Unread, [yours()]) }, Rest),
    ]);
}

#[test]
#[rustfmt::skip]
fn nothing_happens_before_whats_known_is_written() {
    for state in [Resting, InLine, Prepared, LISTENING, Paused] {
        let thread = Thread { state, is_behind: true, ..with([yours()]) };
        let in_doubt = Thread { told: InDoubt { can_be_asked: true }, ..thread.clone() };
        check([("your message", thread, Wait), ("a doubt", in_doubt, Wait)]);
    }
}

#[test]
fn a_thread_is_about_to_start_only_if_whats_waiting_starts_it() {
    let subthreads = |is_awaited| {
        let is_shown = true;
        let what = What::Subthread {
            is_shown,
            is_awaited,
        };
        item("subthread", what, true)
    };
    let go_on = || item("go on", What::GoOn, true);
    for (items, waits_for_you, is_free, expected) in [
        (vec![], None, false, Coming::Nothing),
        (vec![], Some(Failed), true, Coming::Nothing),
        (vec![yours()], None, false, Coming::Starts),
        (vec![yours()], Some(Failed), false, Coming::Held(Failed)),
        (vec![yours()], Some(Failed), true, Coming::Held(Failed)),
        (vec![go_on()], Some(Failed), false, Coming::Held(Failed)),
        (vec![go_on(), yours()], Some(Failed), true, Coming::Starts),
        (vec![subthreads(true)], None, false, Coming::Nothing),
        (vec![subthreads(false)], None, false, Coming::Starts),
        (
            vec![item("past", What::Past, true)],
            None,
            false,
            Coming::Nothing,
        ),
    ] {
        assert_eq!(
            coming(&items, waits_for_you, is_free),
            expected,
            "{items:?} {waits_for_you:?} {is_free}"
        );
        let thread = Thread {
            waiting: items,
            waits_for_you,
            next_turn_is_free: is_free,
            ..with([])
        };
        let does_start = matches!(next(&thread), Next::Start { .. });
        assert_eq!(does_start, expected == Coming::Starts, "{thread:?}");
    }
}

#[test]
fn nothing_starts_or_goes_on_while_its_agent_is_off() {
    let off = |thread: Thread| Thread {
        is_agent_off: true,
        ..thread
    };
    let held = |id: &str| Next::Hold {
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
            Thread {
                state: State::Prepared,
                ..off(with([yours()]))
            },
            Wait,
        ),
    ]);
    let listens = Thread {
        state: LISTENING,
        ..with([yours()])
    };
    assert_eq!(next(&listens), steer(["yours"]));
    assert_ne!(next(&off(listens)), steer(["yours"]));
}

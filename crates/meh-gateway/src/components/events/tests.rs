use super::book::*;
use meh_daemon_common::mcp::events::{EventOccurrence, PollResult};
use meh_proto::id::{EventSubscriptionId, ThreadId, WaitId};
use serde_json::json;

const SECOND: u64 = 1000;
const MINUTE: u64 = 60 * SECOND;
const HOUR: u64 = 60 * MINUTE;
const START: u64 = 1_797_307_200_000;

fn asked(name: &str) -> Subscribed {
    Subscribed {
        owner: format!("{:026}", 1).parse().unwrap(),
        thread: None,
        name: name.into(),
        arguments: json!({"project": "web"}),
    }
}

fn thread(at: u64) -> ThreadId {
    format!("{at:026}").parse().unwrap()
}

fn wait(now_ms: u64) -> EventWait {
    EventWait {
        id: WaitId::made_at(now_ms),
        asked_ms: now_ms,
        until_ms: now_ms + HOUR,
        was_shown: false,
    }
}

fn event(id: &str, at_ms: u64) -> EventOccurrence {
    EventOccurrence {
        event_id: id.into(),
        timestamp: jiff::Timestamp::from_millisecond(at_ms as i64)
            .unwrap()
            .to_string(),
        data: json!({"id": id}),
    }
}

fn page(cursor: Option<&str>, events: impl Into<Vec<EventOccurrence>>) -> PollResult {
    PollResult {
        events: events.into(),
        cursor: cursor.map(str::to_owned),
        ..PollResult::default()
    }
}

struct Desk {
    book: Book,
    id: EventSubscriptionId,
}

impl Desk {
    fn new() -> Self {
        let mut book = Book::default();
        let id = book.subscribe(asked("created"), thread(1), wait(START), START);
        Self { book, id }
    }

    fn joins(&mut self, at: u64, now_ms: u64) {
        let id = self
            .book
            .subscribe(asked("created"), thread(at), wait(now_ms), now_ms);
        assert_eq!(id, self.id, "they share one");
    }

    fn polls_as(&mut self, account: &str, page: PollResult, now_ms: u64) {
        let poll = self.book.poll(self.id, account.into()).unwrap();
        let arrived = Arrived {
            account: poll.account,
            sent_cursor: poll.cursor.is_some(),
            has_dropped_cursor: poll.has_dropped_cursor,
            page,
        };
        self.book.receive(self.id, arrived, now_ms, |_| true);
    }

    fn polls(&mut self, page: PollResult, now_ms: u64) {
        self.polls_as("me", page, now_ms);
    }

    fn outcome(&self, at: u64) -> &meh_link::api::events::EventOutcome {
        &self.book.listeners[&(self.id, thread(at))].outcome
    }

    fn heard(&self, at: u64) -> Vec<&str> {
        let all = self.outcome(at).events.iter();
        all.map(|its| its.id.as_str()).collect()
    }

    fn missed(&self, at: u64) -> Option<u64> {
        self.outcome(at).missed_since_ms
    }

    fn next_ms(&self) -> u64 {
        self.book.subscriptions[&self.id].progress.next_ms
    }

    fn is_told(&mut self, at: u64, now_ms: u64) {
        let listener = self.book.listeners.get_mut(&(self.id, thread(at))).unwrap();
        listener.waits.clear();
        listener.outcome = Default::default();
        listener.over_ms = Some(now_ms);
    }
}

#[test]
fn an_event_comes_once_however_often_the_server_sends_it() {
    let mut desk = Desk::new();
    desk.polls(page(Some("1"), []), START);
    let at = START + 30 * SECOND;
    desk.polls(page(Some("2"), [event("a", at), event("a", at)]), at);
    desk.polls(page(Some("3"), [event("a", at), event("b", at)]), at + 1);
    assert_eq!(desk.heard(1), ["a", "b"]);
    assert_eq!(desk.missed(1), None);
}

#[test]
fn who_joins_later_gets_nothing_from_before_it_joined() {
    let mut desk = Desk::new();
    desk.polls(page(Some("1"), []), START);
    let joined = START + 10 * MINUTE;
    desk.joins(2, joined);
    let mut unknown = event("no-time", joined);
    unknown.timestamp = "yesterday".into();
    let events = [
        event("old", joined - 5 * MINUTE),
        event("clock-is-behind", joined - 30 * SECOND),
        unknown,
    ];
    desk.polls(page(Some("2"), events), joined + SECOND);
    assert_eq!(desk.heard(1), ["old", "clock-is-behind", "no-time"]);
    assert_eq!(desk.heard(2), ["clock-is-behind", "no-time"]);
    let late = event("says-its-old", joined - HOUR);
    desk.polls(page(Some("3"), [late]), joined + MINUTE);
    assert_eq!(
        desk.heard(2),
        ["clock-is-behind", "no-time", "says-its-old"],
        "it came after it had caught up"
    );
}

#[test]
fn a_thread_that_waits_again_gets_what_came_in_between() {
    let mut desk = Desk::new();
    desk.polls(page(Some("1"), [event("a", START)]), START);
    desk.is_told(1, START);
    assert!(!desk.book.is_active(desk.id, START));
    let again = START + 20 * MINUTE;
    desk.joins(1, again);
    desk.polls(page(Some("2"), [event("b", START + MINUTE)]), again);
    assert_eq!(desk.heard(1), ["b"]);
    assert_eq!(desk.missed(1), None, "its cursor knew where it was");
}

#[test]
fn nobody_is_polled_for_once_its_events_wait_for_their_device() {
    let mut desk = Desk::new();
    desk.polls(page(Some("1"), []), START);
    assert!(desk.book.is_active(desk.id, START));
    desk.polls(page(Some("2"), [event("a", START)]), START);
    assert!(!desk.book.is_active(desk.id, START));
    desk.joins(2, START);
    assert!(desk.book.is_active(desk.id, START));
    assert!(
        !desk.book.is_active(desk.id, START + 2 * HOUR),
        "its time is up"
    );
}

#[test]
fn a_truncated_answer_says_that_some_may_be_missing() {
    let mut desk = Desk::new();
    let truncated = |cursor| PollResult {
        truncated: true,
        ..page(Some(cursor), [])
    };
    desk.polls(truncated("1"), START);
    assert_eq!(desk.missed(1), None, "there was nothing to go on from");
    desk.joins(2, START + 5 * SECOND);
    desk.polls(truncated("2"), START + 30 * SECOND);
    assert_eq!(desk.missed(1), Some(START));
    assert_eq!(desk.missed(2), None, "it only just joined");
}

#[test]
fn without_a_cursor_only_a_late_poll_may_have_missed_some() {
    let mut desk = Desk::new();
    desk.polls(page(None, []), START);
    desk.polls(page(None, []), START + 2 * MINUTE);
    assert_eq!(desk.missed(1), None);
    desk.polls(page(None, []), START + 30 * MINUTE);
    assert_eq!(desk.missed(1), Some(START + 2 * MINUTE));

    let mut with_one = Desk::new();
    with_one.polls(page(Some("1"), []), START);
    with_one.polls(page(Some("2"), []), START + 30 * MINUTE);
    assert_eq!(
        with_one.missed(1),
        None,
        "the cursor covers the time between"
    );
}

#[test]
fn a_first_poll_that_comes_late_may_have_missed_some() {
    for (late_ms, missed) in [(MINUTE, None), (HOUR, Some(START))] {
        let mut desk = Desk::new();
        desk.polls(page(Some("1"), []), START + late_ms);
        assert_eq!(desk.missed(1), missed);
    }
}

#[test]
fn an_idle_subscription_without_a_cursor_starts_anew() {
    let mut desk = Desk::new();
    desk.polls(page(None, [event("a", START)]), START);
    desk.is_told(1, START);
    let again = START + 20 * MINUTE;
    desk.joins(1, again);
    let mut late = Desk {
        book: desk.book.clone(),
        id: desk.id,
    };
    desk.polls(page(None, []), again);
    assert_eq!(desk.missed(1), None);
    late.polls(page(None, []), again + 10 * MINUTE);
    assert_eq!(late.missed(1), Some(again));
}

#[test]
fn another_account_drops_the_cursor_and_says_so() {
    let mut desk = Desk::new();
    desk.polls(page(Some("1"), []), START);
    let poll = desk.book.poll(desk.id, "me".into()).unwrap();
    assert_eq!(poll.cursor.as_deref(), Some("1"));
    let poll = desk.book.poll(desk.id, "another".into()).unwrap();
    assert_eq!((poll.cursor, poll.has_dropped_cursor), (None, true));
    desk.polls_as("another", page(Some("7"), []), START + 30 * SECOND);
    assert_eq!(desk.missed(1), Some(START));
    let poll = desk.book.poll(desk.id, "another".into()).unwrap();
    assert_eq!(poll.cursor.as_deref(), Some("7"));
}

#[test]
fn a_server_says_how_often_within_limits() {
    let mut desk = Desk::new();
    let mut next = |ms| {
        let asked = PollResult {
            next_poll_ms: ms,
            ..page(Some("1"), [])
        };
        desk.polls(asked, START);
        desk.next_ms() - START
    };
    assert_eq!(next(None), 30 * SECOND);
    assert_eq!(next(Some(5)), 30 * SECOND);
    assert_eq!(next(Some(2 * MINUTE)), 2 * MINUTE);
    assert_eq!(next(Some(9 * HOUR)), HOUR);
}

#[test]
fn more_pages_come_at_once_unless_they_lead_nowhere() {
    let mut desk = Desk::new();
    let more = |cursor| PollResult {
        has_more: true,
        ..page(cursor, [])
    };
    desk.polls(more(Some("1")), START);
    assert_eq!(desk.next_ms(), START + SECOND);
    desk.polls(more(Some("1")), START);
    assert_eq!(desk.next_ms(), START + 30 * SECOND, "it goes around");
    desk.polls(more(None), START);
    assert_eq!(desk.next_ms(), START + 30 * SECOND);
}

#[test]
fn failures_wait_longer_each_time_and_lose_nothing() {
    let mut desk = Desk::new();
    desk.polls(page(Some("1"), []), START);
    let mut fails = |after| {
        desk.book.fail(desk.id, after, START);
        (desk.next_ms() - START) / SECOND
    };
    let all = [(); 7].map(|()| fails(None));
    assert_eq!(all, [30, 60, 120, 240, 480, 600, 600]);
    assert_eq!(fails(Some(20 * MINUTE)), 1200);
    assert_eq!(fails(Some(9 * HOUR)), 3600);
    let progress = &desk.book.subscriptions[&desk.id].progress;
    assert_eq!(progress.cursor.as_deref(), Some("1"));
    desk.polls(page(Some("2"), [event("a", START)]), START + HOUR);
    assert_eq!((desk.heard(1), desk.missed(1)), (vec!["a"], None));
    desk.book.fail(desk.id, None, START);
    assert_eq!(desk.next_ms() - START, 30 * SECOND);
}

#[test]
fn what_is_too_large_is_cut_and_counted() {
    let mut desk = Desk::new();
    let large = |id| EventOccurrence {
        data: json!("é".repeat(20_000)),
        ..event(id, START)
    };
    desk.polls(page(Some("1"), ["a", "b", "c", "d"].map(large)), START);
    let outcome = desk.outcome(1);
    assert!(outcome.events.iter().all(|its| its.is_truncated));
    assert!(outcome.events.iter().all(|its| its.data.len() <= 16 * 1024));
    assert_eq!((outcome.events.len(), outcome.omitted), (2, 2));
}

#[test]
fn a_thread_without_access_gets_nothing_of_it() {
    let mut desk = Desk::new();
    desk.joins(2, START);
    desk.polls(page(Some("1"), []), START);
    let poll = desk.book.poll(desk.id, "me".into()).unwrap();
    let arrived = Arrived {
        account: poll.account,
        sent_cursor: true,
        has_dropped_cursor: false,
        page: page(Some("2"), [event("a", START)]),
    };
    let only_one = |its| its == thread(1);
    desk.book.receive(desk.id, arrived, START, only_one);
    desk.book.end(desk.id, "no access", |its| !only_one(its));
    assert_eq!(desk.heard(1), ["a"]);
    assert_eq!(desk.heard(2), Vec::<&str>::new());
    assert_eq!(desk.outcome(2).ended.as_deref(), Some("no access"));
    desk.joins(2, START + MINUTE);
    assert_eq!(desk.outcome(2).ended, None, "it may try again");
}

#[test]
fn whats_unused_is_forgotten_after_a_while() {
    let mut desk = Desk::new();
    desk.polls(page(Some("1"), [event("a", START)]), START);
    desk.book.forget_unused(START + 20 * HOUR);
    assert_eq!(desk.heard(1), ["a"], "its device may have been away");
    assert_eq!(
        desk.book.due_ms(desk.id, START + 2 * HOUR),
        Some(START + 25 * HOUR)
    );
    desk.is_told(1, START);
    desk.book.forget_unused(START + 59 * MINUTE);
    assert!(!desk.book.subscriptions.is_empty());
    desk.book.forget_unused(START + HOUR);
    assert_eq!(desk.book, Book::default());
}

#[test]
fn only_fifty_are_polled_for() {
    let mut book = Book::default();
    for at in 0..50 {
        assert!(!book.is_full(START));
        book.subscribe(asked(&format!("e{at}")), thread(1), wait(START), START);
    }
    assert!(book.is_full(START));
    assert!(!book.is_full(START + 2 * HOUR));
}

#[test]
fn what_was_taken_isnt_told_again_and_what_came_meanwhile_is() {
    let mut desk = Desk::new();
    let of_it = desk.book.listeners[&(desk.id, thread(1))].waits[0].id;
    desk.book.show(thread(1), &[of_it].into(), START);
    desk.polls(page(Some("1"), [event("a", START)]), START);
    let (sent, outcome) = desk.book.undelivered(thread(1), &[].into()).unwrap();
    assert_eq!((sent, outcome.events.len()), (of_it, 1));
    desk.polls(page(Some("2"), [event("b", START)]), START + 1);
    desk.book.show(thread(1), &[].into(), START + 2);
    assert!(
        desk.book.undelivered(thread(1), &[].into()).is_some(),
        "its receipt is missing"
    );
    let taken = outcome.taken();
    desk.book.settle(thread(1), of_it, Some(&taken), START + 3);
    assert_eq!(desk.heard(1), ["b"]);
    assert_eq!(desk.book.undelivered(thread(1), &[].into()), None);
    desk.joins(1, START + 4);
    assert_eq!(desk.heard(1), ["b"]);
}

#[test]
fn a_wait_that_was_over_before_its_event_came_leaves_it_for_the_next() {
    let mut desk = Desk::new();
    let of_it = desk.book.listeners[&(desk.id, thread(1))].waits[0].id;
    desk.polls(page(Some("1"), [event("a", START)]), START);
    desk.book.settle(thread(1), of_it, None, START);
    assert_eq!(desk.heard(1), ["a"]);
}

#[test]
fn a_wait_no_device_shows_is_dropped_once_it_had_time_to() {
    let mut desk = Desk::new();
    let online = START + MINUTE;
    assert_eq!(desk.book.orphaned_ms(thread(1), None), None, "it's away");
    let at = desk.book.orphaned_ms(thread(1), Some(online));
    assert_eq!(at, Some(online + 2 * MINUTE));
    desk.book
        .drop_orphans(thread(1), Some(online), online + 2 * MINUTE - 1);
    assert!(desk.book.is_active(desk.id, online));
    desk.book
        .drop_orphans(thread(1), Some(online), online + 2 * MINUTE);
    assert!(!desk.book.is_active(desk.id, online));
}

#[test]
fn a_shown_wait_goes_when_its_cancelled_and_not_before() {
    let mut desk = Desk::new();
    let of_it = desk.book.listeners[&(desk.id, thread(1))].waits[0].id;
    desk.book.show(thread(1), &[].into(), START);
    assert!(desk.book.is_active(desk.id, START), "it isn't saved yet");
    desk.book.show(thread(1), &[of_it].into(), START);
    assert_eq!(desk.book.orphaned_ms(thread(1), Some(START)), None);
    desk.book.show(thread(1), &[].into(), START);
    assert!(!desk.book.is_active(desk.id, START));
}

#[test]
fn a_server_that_sends_too_much_cant_fill_the_outcome() {
    let mut desk = Desk::new();
    let long = |at: usize| EventOccurrence {
        data: json!(null),
        ..event(&format!("{at}-{}", "x".repeat(5000)), START)
    };
    let all: Vec<_> = (0..250).map(long).collect();
    desk.polls(page(Some(&"c".repeat(9000)), all), START);
    let outcome = desk.outcome(1);
    assert_eq!(outcome.events.len() as u64 + outcome.omitted, 250);
    let whole = serde_json::to_string(outcome).unwrap();
    assert!(whole.len() < 40 * 1024, "{}", whole.len());
    let progress = &desk.book.subscriptions[&desk.id].progress;
    assert_eq!((progress.recent.len(), &progress.cursor), (100, &None));
}

#[test]
fn a_server_that_always_has_more_rests_every_ten_pages() {
    let mut desk = Desk::new();
    let rests = (0..20).map(|at| {
        let more = PollResult {
            has_more: true,
            ..page(Some(&at.to_string()), [])
        };
        desk.polls(more, START);
        (desk.next_ms() - START) / SECOND
    });
    let long = rests.filter(|rest| *rest == 30).count();
    assert_eq!(long, 2);
}

#[test]
fn an_end_keeps_what_a_thread_hasnt_got_for_its_next_wait() {
    let mut desk = Desk::new();
    let of_it = desk.book.listeners[&(desk.id, thread(1))].waits[0].id;
    desk.polls(page(Some("1"), [event("a", START)]), START);
    desk.book.end(desk.id, "it's gone", |_| true);
    desk.book.settle(thread(1), of_it, None, START);
    desk.book.forget_unused(START);
    desk.joins(1, START + 1);
    assert_eq!((desk.heard(1), &desk.outcome(1).ended), (vec!["a"], &None));
}

#[test]
fn an_end_that_was_told_is_forgotten() {
    let mut desk = Desk::new();
    let of_it = desk.book.listeners[&(desk.id, thread(1))].waits[0].id;
    desk.polls(page(Some("1"), [event("a", START)]), START);
    desk.book.end(desk.id, "it's gone", |_| true);
    let taken = desk.outcome(1).taken();
    desk.book.settle(thread(1), of_it, Some(&taken), START);
    desk.book.forget_unused(START);
    assert_eq!(desk.book, Book::default());
}

fn owner() -> meh_link::shared::ToolOwner {
    asked("created").owner
}

fn listening(names: &[&str]) -> (Book, Vec<EventSubscriptionId>) {
    let mut book = Book::default();
    for (at, name) in names.iter().enumerate() {
        book.listen(asked(name), thread(at as u64 + 1), START);
    }
    let ids = names.iter().map(|name| book.find(&asked(name)).unwrap());
    let ids = ids.collect();
    (book, ids)
}

#[test]
fn threads_that_listen_by_themselves_take_no_room_of_those_that_wait() {
    let names: Vec<_> = (0..60).map(|at| format!("e{at}")).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    let (book, _) = listening(&names);
    assert!(!book.is_full(START));
}

#[test]
fn whoever_was_due_first_is_polled_next() {
    let (book, ids) = listening(&["a", "b", "c"]);
    let mut state = super::State {
        book,
        ..Default::default()
    };
    for (id, next_ms) in ids.iter().zip([START - 3, START - 2, START - 1]) {
        let its = state.book.subscriptions.get_mut(id).unwrap();
        its.progress.next_ms = next_ms;
    }
    assert_eq!(state.overdue_automatic(ids[0], START), Some(ids[1]));
    state.begin_poll(ids[1], owner(), true, START + HOUR);
    assert_eq!(
        state.overdue_automatic(ids[0], START),
        None,
        "one at a time"
    );
    assert!(state.has_room(owner(), false, START));
    state.end_poll(ids[1]);
    state.limit(owner(), true, START + HOUR);
    assert_eq!(state.overdue_automatic(ids[0], START), None);
    assert_eq!(state.limited_until(owner(), false), 0);
    state.limit(owner(), false, START + 2 * HOUR);
    assert_eq!(state.limited_until(owner(), true), START + 2 * HOUR);
}

#[test]
fn a_poll_whose_subscription_is_gone_takes_no_room() {
    let (book, ids) = listening(&["a", "b"]);
    let mut state = super::State {
        book,
        ..Default::default()
    };
    state.begin_poll(ids[0], owner(), true, START + HOUR);
    assert!(!state.has_room(owner(), true, START));
    state.book.forget_thread(thread(1));
    state.book.forget_unused(START);
    assert!(state.has_room(owner(), true, START));
}

#[test]
fn a_server_may_ask_for_the_shortest_interval_also_without_a_wait() {
    let (book, ids) = listening(&["created"]);
    let mut desk = Desk { book, id: ids[0] };
    desk.polls(page(None, []), START);
    assert_eq!(desk.next_ms(), START + MINUTE);
    let asks = PollResult {
        next_poll_ms: Some(30 * SECOND),
        ..page(None, [])
    };
    desk.polls(asks, START);
    assert_eq!(desk.next_ms(), START + 30 * SECOND);
}

#[test]
fn what_was_missed_before_a_wait_doesnt_end_it() {
    let (book, ids) = listening(&["created"]);
    let mut desk = Desk { book, id: ids[0] };
    desk.polls(page(None, []), START);
    desk.polls(page(None, []), START + HOUR);
    assert!(desk.missed(1).is_some());
    desk.joins(1, START + HOUR);
    assert!(desk.outcome(1).is_empty());
}

#[test]
fn an_expired_wait_leaves_its_event_to_the_thread_that_listens() {
    let (book, ids) = listening(&["created"]);
    let mut desk = Desk { book, id: ids[0] };
    desk.joins(1, START);
    desk.polls(page(Some("1"), [event("a", START)]), START);
    let later = START + 26 * HOUR;
    desk.book.forget_unused(later);
    assert_eq!(desk.book.due_ms(desk.id, later), None, "nothing to do");
    let sent = Default::default();
    let (_, outcome) = desk.book.undelivered_automatic(thread(1), &sent).unwrap();
    assert_eq!(outcome.events.len(), 1);
}

#[test]
fn whats_taken_back_stays_so_until_the_device_says_it_heard() {
    let (mut book, ids) = listening(&["created"]);
    let (id, sent) = (ids[0], Default::default());
    book.tells(thread(1), id);
    book.stop_listening(thread(1), |_| false, |_| true);
    book.listen(asked("created"), thread(1), START);
    book.forget_unused(START + 30 * HOUR);
    let (_, outcome) = book.undelivered_automatic(thread(1), &sent).unwrap();
    assert!(outcome.says_only_that_it_ended());
    book.settle_automatic(thread(1), id, true, None);
    assert_eq!(book.undelivered_automatic(thread(1), &sent), None);
    assert!(book.is_active(id, START), "it listens again");
}

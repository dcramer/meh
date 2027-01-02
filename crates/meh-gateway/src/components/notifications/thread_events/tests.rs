use super::*;
use meh_proto::{
    event::{Checks, CutOff, Event, EventKind, PrState, PrStatus, PullRequest, TurnEnd, Usage},
    id::{DeviceId, MessageId, ProfileId, ProjectId, QuestionId},
    thread::WaitsForYou,
};

const MINUTE: u64 = MINUTE_MS;

struct Bench {
    thread: ThreadId,
    listed: Listed,
    row: Option<Row>,
    read: Vec<Happened>,
    around: Around,
}

impl Bench {
    fn new() -> Self {
        Self {
            thread: ThreadId::made_at(1),
            listed: Listed::new(
                DeviceId::made_at(1),
                ProjectId::made_at(1),
                meh_testing::thread_summary("Fix it", ProfileId::made_at(1), 0),
            ),
            row: None,
            read: vec![],
            around: Around::default(),
        }
    }

    fn at(&mut self, now_ms: u64) -> &mut Self {
        self.around.now_ms = now_ms;
        self
    }

    fn hears(&mut self, kind: EventKind) -> &mut Self {
        let before = self.listed.clone();
        let event = Event {
            seq: before.summary.seq + 1,
            at_ms: self.around.now_ms,
            kind,
        };
        self.listed.changes(|summary| {
            summary.note_what_shows();
            summary.apply(&event).unwrap();
        });
        self.reported(Some(&before))
    }

    fn reported(&mut self, before: Option<&Listed>) -> &mut Self {
        let row = self.row.as_ref();
        match next(row, before, self.thread, &self.listed, self.around) {
            Next::Stay => {}
            Next::Put(row) => self.row = Some(*row),
            Next::Read => self.read.extend(self.row.take().map(|row| row.is.what)),
        }
        self
    }

    fn turn(&mut self, end: TurnEnd) -> &mut Self {
        let usage = Usage::default();
        self.hears(EventKind::TurnStarted)
            .hears(EventKind::turn_finished(end, usage))
    }

    fn row(&self) -> &Row {
        self.row.as_ref().expect("it has a notification")
    }

    fn what(&self) -> &Happened {
        &self.row().is.what
    }
}

fn asked(id: QuestionId) -> EventKind {
    EventKind::Asked {
        id,
        question: "Which?".into(),
        choices: vec![],
        pick: None,
        blocks: false,
        offer: None,
    }
}

fn merged() -> EventKind {
    EventKind::PrChanged {
        pr: PullRequest {
            node: String::new(),
            title: String::new(),
            number: 65,
            url: String::new(),
            state: PrState::Merged,
            checks: Checks::None,
            changes_requested: false,
            status: PrStatus::of(PrState::Merged, Checks::None, false),
        },
        note: String::new(),
    }
}

fn checks_fail() -> EventKind {
    let EventKind::PrChanged { pr, note } = merged() else {
        unreachable!()
    };
    let pr = PullRequest {
        state: PrState::Open,
        checks: Checks::Failing,
        status: PrStatus::ChecksFail,
        ..pr
    };
    EventKind::PrChanged { pr, note }
}

fn because(why: &str) -> EventKind {
    EventKind::Unread {
        unread: true,
        because: Some(why.to_owned()),
    }
}

fn read() -> EventKind {
    EventKind::Unread {
        unread: false,
        because: None,
    }
}

#[test]
fn finishing_waits_until_there_was_time_to_read_it() {
    let mut bench = Bench::new();
    bench.at(MINUTE).turn(TurnEnd::Finished);
    assert_eq!(bench.what(), &Happened::Finished);
    assert_eq!(bench.row().is.came_ms, MINUTE + TIME_TO_READ_MS);

    let mut away = Bench::new();
    away.around.is_away = true;
    away.at(MINUTE).turn(TurnEnd::Finished);
    assert_eq!(away.row().is.came_ms, MINUTE, "nobody is there to read it");
}

#[test]
fn a_question_and_a_failure_come_at_once() {
    let mut bench = Bench::new();
    bench
        .at(MINUTE)
        .hears(EventKind::TurnStarted)
        .hears(asked(QuestionId::made_at(1)));
    assert_eq!(bench.row().is.came_ms, MINUTE);
    assert!(bench.what().needs_you() && !bench.row().rang);

    let mut bench = Bench::new();
    let error = "the network is down".into();
    bench.at(MINUTE).turn(TurnEnd::Failed { error });
    assert_eq!(bench.row().is.came_ms, MINUTE);
    let Happened::Failed { text } = bench.what() else {
        panic!("{:?}", bench.what());
    };
    assert!(text.contains("network"), "{text}");
}

#[test]
fn a_question_stays_until_its_answered() {
    let id = QuestionId::made_at(1);
    let mut bench = Bench::new();
    bench.hears(EventKind::TurnStarted).hears(asked(id));
    bench.hears(read());
    assert!(bench.what().needs_you());
    bench.hears(EventKind::Answered {
        id,
        answer: "1".into(),
        device: DeviceId::made_at(1),
        queued: false,
        from: None,
    });
    assert_eq!((bench.row.is_none(), bench.read.len()), (true, 1));
}

#[test]
fn a_thread_has_one_unread_notification_and_newer_news_takes_its_place() {
    let mut bench = Bench::new();
    bench.at(MINUTE).turn(TurnEnd::Finished);
    let first = bench.row().is.id.clone();
    let long_after = MINUTE + 2 * TIME_TO_READ_MS;
    bench.at(long_after).turn(TurnEnd::Finished);
    assert_ne!(bench.row().is.id, first);
    assert_eq!(
        bench.row().is.came_ms,
        long_after,
        "it was in the list already"
    );
    bench
        .hears(merged())
        .hears(EventKind::archived(Archived::Merged));
    let archived = Happened::Archived {
        why: Archived::Merged,
        pr: Some(65),
    };
    assert_eq!(bench.what(), &archived);
    assert!(bench.row().rang, "that's no reason to ring");
    assert!(bench.read.is_empty(), "archiving isn't reading");
}

#[test]
fn a_thread_that_goes_because_its_newest_was_closed_says_which_that_was() {
    let mut bench = Bench::new();
    let EventKind::PrChanged { pr, note } = merged() else {
        unreachable!()
    };
    let closed = PullRequest {
        number: 70,
        url: "https://github.com/acme/api/pull/70".into(),
        state: PrState::Closed,
        status: PrStatus::Closed,
        ..pr
    };
    bench
        .at(MINUTE)
        .hears(merged())
        .hears(EventKind::PrChanged { pr: closed, note })
        .hears(EventKind::archived(Archived::Closed));
    let archived = Happened::Archived {
        why: Archived::Closed,
        pr: Some(70),
    };
    assert_eq!(bench.what(), &archived);
}

#[test]
fn a_thread_that_works_again_keeps_what_you_havent_read_and_rings_once_for_it() {
    let mut bench = Bench::new();
    bench.at(MINUTE).turn(TurnEnd::Finished);
    bench.row.as_mut().unwrap().rang = true;
    bench.at(20 * MINUTE).hears(EventKind::TurnStarted);
    assert_eq!(bench.what(), &Happened::Finished);
    let usage = Usage::default();
    let end = TurnEnd::Finished;
    bench.hears(EventKind::turn_finished(end, usage));
    assert!(bench.row().rang);
    let error = "gone".into();
    bench.turn(TurnEnd::Failed { error });
    assert!(!bench.row().rang, "a failure is worth another");
}

#[test]
fn reading_the_thread_reads_it() {
    let mut bench = Bench::new();
    bench.turn(TurnEnd::Finished).hears(read());
    assert_eq!(bench.read, [Happened::Finished]);
    let again = bench.listed.clone();
    bench.reported(Some(&again));
    assert!(bench.row.is_none());
}

#[test]
fn archiving_a_thread_reads_its_notification() {
    let archived = |why| {
        let mut bench = Bench::new();
        bench.turn(TurnEnd::Finished);
        bench.hears(EventKind::archived(why));
        bench.row.is_some()
    };
    assert!(!archived(Archived::ByHand));
    assert!(!archived(Archived::WithParent));
}

#[test]
fn subthreads_only_notify_when_they_need_you() {
    let mut bench = Bench::new();
    bench
        .listed
        .changes(|summary| summary.parent = Some(ThreadId::made_at(9)));

    bench.at(MINUTE).turn(TurnEnd::Finished);
    assert!(bench.row.is_none());

    bench.at(2 * MINUTE).hears(EventKind::Unread {
        unread: true,
        because: None,
    });
    assert!(bench.row.is_none());

    let error = "boom".into();
    bench.at(3 * MINUTE).turn(TurnEnd::Failed { error });
    assert!(bench.row.is_none());

    let before = bench.listed.clone();
    bench.listed.changes(|summary| summary.unread = Some(99));
    bench.at(4 * MINUTE).reported(Some(&before));
    assert!(
        bench.row.is_none(),
        "stale unread from an older worker never notifies on a subthread"
    );

    let question = QuestionId::made_at(1);
    bench
        .at(5 * MINUTE)
        .hears(EventKind::TurnStarted)
        .hears(asked(question));
    assert!(bench.what().needs_you());

    bench.at(6 * MINUTE).hears(EventKind::Answered {
        id: question,
        answer: "yes".into(),
        device: DeviceId::made_at(1),
        queued: false,
        from: None,
    });
    assert!(bench.row.is_none());

    bench
        .at(7 * MINUTE)
        .hears(merged())
        .hears(EventKind::archived(Archived::Merged));
    assert!(
        bench.row.is_none(),
        "auto-archiving a merged subthread does not create an unread entry"
    );

    let mut adopted = Bench::new();
    adopted.at(MINUTE).turn(TurnEnd::Finished);
    assert!(adopted.row.is_some());
    adopted.hears(EventKind::ParentChanged {
        parent: Some(meh_proto::event::Sender {
            thread: ThreadId::made_at(9),
            title: "Parent".into(),
        }),
    });
    assert!(adopted.row.is_none());
    assert_eq!(adopted.read, [Happened::Finished]);

    let mut legacy = Bench::new();
    legacy.listed.changes(|summary| {
        summary.parent = Some(ThreadId::made_at(9));
        summary.unread = Some(4);
        summary.unread_because = Some("old".into());
    });
    legacy
        .at(8 * MINUTE)
        .hears(EventKind::ParentChanged { parent: None });
    assert!(
        legacy.row.is_none(),
        "detaching a pre-upgrade subthread never resurrects a stale unread notification"
    );
}

#[test]
fn a_thread_that_went_unused_isnt_news() {
    let mut bench = Bench::new();
    bench.at(MINUTE).turn(TurnEnd::Finished).hears(read());
    bench
        .at(30 * 24 * 60 * MINUTE)
        .hears(EventKind::archived(Archived::Unused));
    assert!(bench.row.is_none(), "you read it a month ago");
}

#[test]
fn only_what_changed_is_news() {
    let mut bench = Bench::new();
    bench.turn(TurnEnd::Finished);
    bench.row = None;
    let same = bench.listed.clone();
    bench.reported(Some(&same));
    assert!(
        bench.row.is_none(),
        "it was unread before the gateway kept any"
    );
    bench.at(2 * NEWS_FOR_MS).reported(None);
    assert!(
        bench.row.is_none(),
        "an old thread of a device that just joined"
    );
    bench.at(MINUTE).reported(None);
    assert!(
        bench.row.is_some(),
        "it came and went while the gateway was off"
    );
}

#[test]
fn what_you_mark_as_unread_is_there_at_once_and_never_rings() {
    let mut bench = Bench::new();
    bench.at(MINUTE).turn(TurnEnd::Finished).hears(read());
    bench.around.is_put_back = true;
    bench.at(9 * MINUTE).hears(EventKind::Unread {
        unread: true,
        because: None,
    });
    let row = bench.row();
    assert_eq!(
        (row.is.at_ms, row.is.came_ms, row.rang),
        (MINUTE, MINUTE, true)
    );
}

#[test]
fn a_reason_to_look_comes_with_those_words_and_isnt_a_failure() {
    let mut bench = Bench::new();
    bench.turn(TurnEnd::Finished).hears(checks_fail());
    let text = "Checks still fail on #71: ios.".to_owned();
    bench.hears(because(&text));
    let about = About::PullRequest;
    assert_eq!(bench.what(), &Happened::Unread { text, about });
}

#[test]
fn a_reason_to_look_from_during_a_turn_comes_when_it_ends_and_only_once() {
    const WHY: &str = "maria requested changes on #65.";
    let ends = |end| EventKind::turn_finished(end, Usage::default());
    let paused = |cut_off| EventKind::Paused {
        window: String::new(),
        until_ms: MINUTE,
        auto_resume: true,
        tries_again: false,
        cut_off,
    };
    let news = || EventKind::UserMessage {
        id: MessageId::made_at(1),
        content: vec![],
        device: None,
        queued: true,
        from: None,
        artifact: None,
        reply_to: None,
    };
    let again = || [news(), EventKind::Resumed, EventKind::TurnStarted];
    let over = |end| vec![ends(end)];
    let error = "the network is down".to_owned();
    let limit = [paused(None), ends(TurnEnd::Interrupted)];
    let cut_off = [paused(Some(CutOff::Meh))];
    let done = || again().into_iter().chain(over(TurnEnd::Finished));
    for (then, also) in [
        (over(TurnEnd::Finished), ""),
        (over(TurnEnd::Interrupted), ""),
        (over(TurnEnd::Failed { error }), "network"),
        (limit.into_iter().chain(done()).collect(), ""),
        (cut_off.into_iter().chain(done()).collect(), ""),
    ] {
        let mut bench = Bench::new();
        bench.hears(EventKind::TurnStarted);
        bench.hears(because(WHY));
        assert!(bench.row.is_none(), "it still works on it");
        for kind in then.clone() {
            bench.hears(kind);
        }
        let has_failed = !also.is_empty();
        let text = match bench.what() {
            Happened::Failed { text } if has_failed => text,
            Happened::Unread { text, .. } if !has_failed => text,
            other => panic!("{then:?}: {other:?}"),
        };
        assert!(
            text.contains(WHY) && text.contains(also),
            "{then:?}: {text}"
        );

        let id = bench.row().is.id.clone();
        bench.turn(TurnEnd::Interrupted);
        assert_eq!(bench.row().is.id, id, "{then:?}: it's still the same");
        let (text, about) = (WHY.to_owned(), About::Other);
        assert_eq!(bench.what(), &Happened::Unread { text, about }, "{then:?}");
        bench.hears(news()).turn(TurnEnd::Finished);
        assert_eq!(bench.what(), &Happened::Finished, "{then:?}");
    }
}

#[test]
fn failing_checks_are_only_news_once_the_agent_gave_up() {
    let mut bench = Bench::new();
    bench.turn(TurnEnd::Finished).hears(checks_fail());
    assert_eq!(bench.what(), &Happened::Finished);
}

#[test]
fn a_thread_held_until_you_write_needs_you_until_you_do() {
    let mut bench = Bench::new();
    bench.at(MINUTE).turn(TurnEnd::Finished);
    let hold = |bench: &mut Bench, why| {
        let before = bench.listed.clone();
        bench.listed.changes(|summary| {
            summary.waits_for_you = why;
            summary.waiting_since_ms = why.map(|_| 2 * MINUTE);
        });
        bench.reported(Some(&before));
    };
    hold(&mut bench, Some(WaitsForYou::OutOfTurns));
    let id = bench.row().is.id.clone();
    assert!(bench.what().needs_you() && !bench.row().rang);
    bench.at(3 * MINUTE).hears(because("Another says hi."));
    bench.hears(read());
    assert_eq!(bench.row().is.id, id, "reading it isn't writing to it");
    hold(&mut bench, None);
    assert_eq!((bench.row.is_none(), bench.read.len()), (true, 1));

    for why in [WaitsForYou::YouStoppedIt, WaitsForYou::NoRoom] {
        let mut bench = Bench::new();
        bench.turn(TurnEnd::Interrupted);
        hold(&mut bench, Some(why));
        assert!(bench.row.is_none(), "{why:?}");
        let text = "Another says hi.".to_owned();
        bench.hears(because(&text));
        let about = About::Held;
        assert_eq!(bench.what(), &Happened::Unread { text, about }, "{why:?}");
    }
}

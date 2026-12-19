use super::*;
use meh_proto::{
    event::{Checks, CutOff, Event, EventKind, ModelChoice, PrState, PullRequest, TurnEnd, Usage},
    id::{DeviceId, MessageId, ProfileId, QuestionId},
};

const MINUTE: u64 = MINUTE_MS;

struct Bench {
    thread: ThreadId,
    summary: Summary,
    row: Option<Row>,
    read: Vec<Happened>,
    around: Around,
}

impl Bench {
    fn new() -> Self {
        let choice = ModelChoice {
            model: "m".into(),
            effort: None,
        };
        let kind = EventKind::Created {
            title: "Fix it".into(),
            profile: ProfileId::made_at(1),
            choice,
            parent: None,
        };
        let created = Event {
            seq: 1,
            at_ms: 0,
            kind,
        };
        Self {
            thread: ThreadId::made_at(1),
            summary: Summary::start(&created).unwrap(),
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
        let before = self.summary.clone();
        self.summary.note_what_shows();
        let event = Event {
            seq: before.seq + 1,
            at_ms: self.around.now_ms,
            kind,
        };
        self.summary.apply(&event).unwrap();
        self.reported(Some(&before))
    }

    fn reported(&mut self, before: Option<&Summary>) -> &mut Self {
        let row = self.row.as_ref();
        match next(row, before, self.thread, &self.summary, self.around) {
            Next::Stay => {}
            Next::Put(row) => self.row = Some(*row),
            Next::Read => self.read.extend(self.row.take().map(|row| row.is.what)),
        }
        self
    }

    fn turn(&mut self, end: TurnEnd) -> &mut Self {
        let usage = Usage::default();
        self.hears(EventKind::TurnStarted)
            .hears(EventKind::TurnFinished {
                end,
                usage: usage.into(),
            })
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
            number: 65,
            url: String::new(),
            state: PrState::Merged,
            checks: Checks::None,
            changes_requested: false,
        },
        note: String::new(),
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
    bench.hears(merged()).hears(EventKind::Archived {
        why: Archived::Merged,
    });
    let archived = Happened::Archived {
        why: Archived::Merged,
        pr: Some(65),
    };
    assert_eq!(bench.what(), &archived);
    assert!(bench.row().rang, "that's no reason to ring");
    assert!(bench.read.is_empty(), "archiving isn't reading");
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
    bench.hears(EventKind::TurnFinished {
        end,
        usage: usage.into(),
    });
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
    let again = bench.summary.clone();
    bench.reported(Some(&again));
    assert!(bench.row.is_none());
}

#[test]
fn what_you_archived_is_read_and_what_went_along_by_itself_isnt() {
    let archived = |why, is_put_away_by_you| {
        let mut bench = Bench::new();
        bench.turn(TurnEnd::Finished);
        bench.around.is_put_away_by_you = is_put_away_by_you;
        bench.hears(EventKind::Archived { why });
        bench.row.is_some()
    };
    assert!(!archived(Archived::ByHand, true));
    assert!(!archived(Archived::WithParent, true));
    assert!(archived(Archived::WithParent, false));
}

#[test]
fn a_thread_that_went_with_nothing_in_it_isnt_news() {
    let mut bench = Bench::new();
    bench.at(MINUTE).turn(TurnEnd::Finished).hears(read());
    bench.at(25 * 60 * MINUTE).hears(EventKind::Archived {
        why: Archived::Empty,
    });
    assert!(bench.row.is_none(), "you read it a day ago");
}

#[test]
fn only_what_changed_is_news() {
    let mut bench = Bench::new();
    bench.turn(TurnEnd::Finished);
    bench.row = None;
    let same = bench.summary.clone();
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
fn a_reason_to_look_makes_it_a_failure_with_those_words() {
    let mut bench = Bench::new();
    bench.turn(TurnEnd::Finished);
    let why = "Checks still fail on #71: ios.".to_owned();
    bench.hears(EventKind::Unread {
        unread: true,
        because: Some(why.clone()),
    });
    assert_eq!(bench.what(), &Happened::Failed { text: why });
}

#[test]
fn a_reason_to_look_from_during_a_turn_comes_when_it_ends_and_only_once() {
    const WHY: &str = "maria asked for changes on #65.";
    let ends = |end| EventKind::TurnFinished {
        end,
        usage: Usage::default().into(),
    };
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
        bench.hears(EventKind::Unread {
            unread: true,
            because: Some(WHY.to_owned()),
        });
        assert!(bench.row.is_none(), "it still works on it");
        for kind in then.clone() {
            bench.hears(kind);
        }
        let Happened::Failed { text } = bench.what() else {
            panic!("{then:?}: {:?}", bench.what());
        };
        assert!(
            text.contains(WHY) && text.contains(also),
            "{then:?}: {text}"
        );

        let id = bench.row().is.id.clone();
        bench.turn(TurnEnd::Interrupted);
        assert_eq!(bench.row().is.id, id, "{then:?}: it's still the same");
        let why = WHY.to_owned();
        assert_eq!(bench.what(), &Happened::Failed { text: why }, "{then:?}");
        bench.hears(news()).turn(TurnEnd::Finished);
        assert_eq!(bench.what(), &Happened::Finished, "{then:?}");
    }
}

#[test]
fn failing_checks_are_only_news_once_the_agent_gave_up() {
    let mut bench = Bench::new();
    let EventKind::PrChanged { pr, note } = merged() else {
        unreachable!()
    };
    let pr = PullRequest {
        state: PrState::Open,
        checks: Checks::Failing,
        ..pr
    };
    bench.turn(TurnEnd::Finished);
    bench.hears(EventKind::PrChanged { pr, note });
    assert_eq!(bench.what(), &Happened::Finished);
}

#[test]
fn a_finished_thread_rings_only_if_you_left_before_it_was_listed() {
    let came = 60 * MINUTE_MS;
    let hearing = |used: u64, now: u64| Hearing::of(came, used * MINUTE_MS, now * MINUTE_MS);
    assert_eq!(hearing(61, 61), Hearing::WasSeen);
    assert_eq!(hearing(61, 90), Hearing::WasSeen, "you left later");
    assert_eq!(
        hearing(58, 60),
        Hearing::MayBeSeen,
        "you may just be reading"
    );
    assert_eq!(hearing(58, 63), Hearing::Rings);
    assert_eq!(hearing(20, 60), Hearing::Rings);
}

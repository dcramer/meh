use super::*;
use crate::sidebar::tests::Bench;
use meh_link::api::ErrorCode;
use meh_proto::event::Event;
use serde_json::json;

const NOW: u64 = 1_797_300_000_000;
const LATER: u64 = NOW + LOOKS_BEFORE_IT_GIVES_BACK_MS;

struct Home(meh_testing::Folder);

impl Home {
    fn new() -> Self {
        Self(meh_testing::Folder::new())
    }

    fn open(&self) -> Answers {
        Answers::open(file(&self.0))
    }
}

fn same<T: std::str::FromStr<Err: std::fmt::Debug>>(number: u64) -> T {
    format!("{number:026}").parse().unwrap()
}

fn gateway() -> DeviceId {
    same(1)
}

fn own() -> DeviceId {
    same(2)
}

fn question(number: u64) -> QuestionId {
    same(number)
}

fn says(thread: ThreadId, question: QuestionId, text: &str) -> Writing {
    Writing {
        gateway: gateway(),
        thread,
        question,
        after: 3,
        text: text.into(),
        typed: Some(text.into()),
    }
}

fn sends(answers: &mut Answers, now_ms: u64) -> Option<u64> {
    let mut going = answers.next(gateway(), now_ms);
    assert!(going.len() < 2, "{going:?}");
    going.pop().map(|(number, _)| number)
}

fn goes(answers: &mut Answers, writing: Writing) -> u64 {
    answers.add(writing, NOW);
    sends(answers, NOW).expect("it goes")
}

fn unreachable() -> ClientError {
    ClientError::Unreachable {
        address: "atlas".into(),
    }
}

fn went(answers: &mut Answers, number: u64, error: ClientError) -> Option<Notice> {
    answers.went(number, Err(error), ToString::to_string, NOW)
}

fn refused() -> ClientError {
    ClientError::Refused {
        code: ErrorCode::Refused,
        message: "nothing waits for that".into(),
    }
}

fn looks(answers: &mut Answers, now_ms: u64) -> Vec<Look> {
    answers.looks(gateway(), own(), now_ms)
}

#[test]
fn one_that_never_got_there_waits_and_goes_again_when_the_gateway_is_back() {
    let home = Home::new();
    let mut answers = home.open();
    let number = goes(&mut answers, says(ThreadId::made_at(1), question(1), "Yes"));
    assert_eq!(went(&mut answers, number, unreachable()), None);
    assert!(answers.is_going(question(1)) && file(&home.0).exists());
    assert_eq!(answers.gives_back(LATER), [], "it can wait");
    assert_eq!(sends(&mut answers, NOW), None, "it rests");
    answers.is_back(NOW);
    assert_eq!(sends(&mut answers, NOW), Some(number));
}

#[test]
fn one_for_the_wrong_gateway_is_back_at_once() {
    let home = Home::new();
    let mut answers = home.open();
    let number = goes(&mut answers, says(ThreadId::made_at(1), question(1), "Yes"));
    let address = "atlas".into();
    let notice = went(&mut answers, number, ClientError::WrongGateway { address });
    let Some(Notice::Back(answer, Why::Failed { is_certain, .. })) = notice else {
        panic!("{notice:?}");
    };
    assert_eq!((answer.typed.as_deref(), is_certain), (Some("Yes"), true));
    assert!(!answers.is_going(question(1)) && !answers.is_waiting());
    assert!(!file(&home.0).exists());
}

#[test]
fn one_that_was_lost_on_the_way_goes_again_while_its_still_asked() {
    let home = Home::new();
    let mut answers = home.open();
    let number = goes(&mut answers, says(ThreadId::made_at(1), question(1), "Yes"));
    went(&mut answers, number, ClientError::Lost);
    assert_eq!(sends(&mut answers, NOW), None, "it looks first");
    assert_eq!(looks(&mut answers, NOW).len(), 1);
    assert_eq!(answers.looked(number, Ok(Found::Nothing), NOW), None);
    let later = NOW + TRIES_AFTER_MS[0];
    assert_eq!(sends(&mut answers, later), Some(number));
    assert_eq!(went(&mut answers, number, refused()), None);
    looks(&mut answers, later);
    let notice = answers.looked(number, Ok(Found::Its), later);
    assert!(matches!(notice, Some(Notice::Arrived(_))), "{notice:?}");
}

#[test]
fn one_nobody_heard_back_about_is_looked_for_before_its_words_are_back() {
    for (found, error, arrived) in [
        (Found::Its, ClientError::Lost, true),
        (Found::Its, refused(), true),
        (Found::Nothing, refused(), false),
        (Found::Another, refused(), false),
        (Found::Another, ClientError::Lost, false),
    ] {
        {
            let home = Home::new();
            let mut answers = home.open();
            let number = goes(&mut answers, says(ThreadId::made_at(1), question(1), "Yes"));
            assert_eq!(went(&mut answers, number, error), None);
            assert!(answers.is_going(question(1)), "it isn't known yet");
            assert_eq!(looks(&mut answers, NOW).len(), 1);
            assert_eq!(looks(&mut answers, NOW).len(), 0, "one at a time");
            let notice = answers.looked(number, Ok(found), NOW);
            assert_eq!(matches!(notice, Some(Notice::Arrived(_))), arrived);
            assert_eq!(matches!(notice, Some(Notice::Back(..))), !arrived);
        }
    }
}

#[test]
fn words_are_back_after_a_while_and_leave_once_it_shows_that_they_arrived() {
    let home = Home::new();
    let mut answers = home.open();
    let number = goes(&mut answers, says(ThreadId::made_at(1), question(1), "Yes"));
    went(&mut answers, number, ClientError::Lost);
    assert_eq!(answers.gives_back(LATER - 1), []);
    let back = answers.gives_back(LATER);
    let [Notice::Back(_, Why::Failed { is_certain, .. })] = &back[..] else {
        panic!("{back:?}");
    };
    assert!(!is_certain);
    assert_eq!(answers.gives_back(LATER), [], "it's said once");
    assert!(!answers.is_going(question(1)) && answers.is_waiting());

    let mut answers = home.open();
    assert_eq!(
        answers.gives_back(LATER),
        [],
        "they were back before it closed"
    );
    let [look] = &looks(&mut answers, NOW)[..] else {
        panic!("it still looks");
    };
    let notice = answers.looked(look.number, Ok(Found::Its), NOW);
    assert!(matches!(
        notice,
        Some(Notice::Arrived(Answer { is_back: true, .. }))
    ));
}

#[test]
fn one_that_arrives_after_its_words_were_back_takes_them_along() {
    for (found, was_taken) in [(Found::Its, true), (Found::Nothing, false)] {
        let home = Home::new();
        let mut answers = home.open();
        let mut bench = Bench::new();
        let asks = |summary: &mut meh_proto::thread::Summary| summary.question = Some(question(1));
        let thread = bench.thread("a", asks);
        let number = goes(&mut answers, says(thread, question(1), "Yes"));
        went(&mut answers, number, ClientError::Lost);
        answers.tidy(&bench.index, &BTreeSet::new(), gateway(), NOW);
        assert_eq!(looks(&mut answers, NOW).len(), 1);
        let lost = Err(ClientError::Lost);
        assert_eq!(answers.looked(number, lost, NOW), None);
        assert_eq!(answers.gives_back(LATER).len(), 1);
        assert_eq!(looks(&mut answers, LATER).len(), 1);

        let listed = bench.index.threads.get_mut(&thread).unwrap();
        listed.summary.question = None;
        answers.tidy(&bench.index, &BTreeSet::new(), gateway(), NOW);
        assert_eq!(answers.looked(number, Ok(Found::Nothing), NOW), None);
        assert_eq!(looks(&mut answers, NOW).len(), 1, "that began before");
        let notice = answers.looked(number, Ok(found), NOW);
        assert_eq!(matches!(notice, Some(Notice::Arrived(_))), was_taken);
        assert!(!answers.is_waiting());
        assert!(!file(&home.0).exists());
    }
}

#[test]
fn it_looks_less_and_less_often_until_the_gateway_is_back() {
    let home = Home::new();
    let mut answers = home.open();
    let number = goes(&mut answers, says(ThreadId::made_at(1), question(1), "Yes"));
    went(&mut answers, number, ClientError::Lost);
    let mut now = NOW;
    for wait in TRIES_AFTER_MS {
        assert_eq!(looks(&mut answers, now).len(), 1);
        assert_eq!(answers.looked(number, Err(ClientError::Lost), now), None);
        assert_eq!(looks(&mut answers, now + wait - 1).len(), 0);
        now += wait;
    }
    looks(&mut answers, now);
    answers.looked(number, Err(ClientError::Lost), now);
    answers.is_back(now);
    assert_eq!(looks(&mut answers, now).len(), 1);
}

#[test]
fn an_answer_outlives_the_app_with_its_words() {
    let home = Home::new();
    let mut answers = home.open();
    let thread = ThreadId::made_at(1);
    goes(&mut answers, says(thread, question(1), "Yes"));
    let tapped = Writing {
        typed: None,
        ..says(thread, question(2), "No")
    };
    goes(&mut answers, tapped);
    let mut answers = home.open();
    assert!(answers.is_going(question(1)) && answers.is_going(question(2)));
    assert_eq!(
        answers.gives_back(LATER),
        [],
        "it may never have been online"
    );
    answers.is_back(NOW);
    let back = answers.gives_back(LATER);
    let closed = |notice: &Notice| matches!(notice, Notice::Back(_, Why::Closed));
    assert!(back.len() == 2 && back.iter().all(closed), "{back:?}");
}

#[test]
fn what_becomes_of_one_answer_leaves_the_next_alone() {
    let home = Home::new();
    let mut answers = home.open();
    let thread = ThreadId::made_at(1);
    let first = goes(&mut answers, says(thread, question(1), "Yes"));
    let second = goes(&mut answers, says(thread, question(2), "No"));
    let notice = answers.went(first, Ok(()), ToString::to_string, NOW);
    assert!(matches!(notice, Some(Notice::Arrived(it)) if it.question == question(1)));
    assert!(answers.is_going(question(2)));
    assert!(
        home.open().is_going(question(2)),
        "its words are still kept"
    );
    let address = "atlas".into();
    let notice = went(&mut answers, second, ClientError::WrongGateway { address });
    assert!(matches!(notice, Some(Notice::Back(it, _)) if it.text == "No"));
}

#[test]
fn one_that_arrived_is_on_its_way_until_the_list_says_so() {
    let home = Home::new();
    let mut answers = home.open();
    let mut bench = Bench::new();
    let asks = |summary: &mut meh_proto::thread::Summary| summary.question = Some(question(1));
    let thread = bench.thread("a", asks);
    let number = goes(&mut answers, says(thread, question(1), "Yes"));
    answers.went(number, Ok(()), ToString::to_string, NOW);
    assert!(!file(&home.0).exists());
    answers.tidy(&bench.index, &BTreeSet::new(), gateway(), NOW);
    assert!(answers.on_its_way(thread).is_some());
    let listed = bench.index.threads.get_mut(&thread).unwrap();
    listed.summary.question = Some(question(2));
    answers.tidy(&bench.index, &BTreeSet::new(), gateway(), NOW);
    assert!(answers.on_its_way(thread).is_none());
}

#[test]
fn an_answer_moves_with_its_thread_and_goes_when_thats_deleted() {
    let home = Home::new();
    let mut answers = home.open();
    let mut bench = Bench::new();
    let thread = bench.thread("a", |_| {});
    let number = goes(&mut answers, says(thread, question(1), "Yes"));
    went(&mut answers, number, ClientError::Lost);
    let other = DeviceId::made_at(9);
    assert_eq!(answers.looks(other, own(), NOW).len(), 0);
    answers.tidy(&bench.index, &BTreeSet::new(), other, NOW);
    assert_eq!(answers.looks(other, own(), NOW).len(), 1);
    bench.index.threads.clear();
    answers.tidy(&bench.index, &BTreeSet::new(), gateway(), NOW);
    assert!(answers.is_going(question(1)), "that's another gateway");
    answers.tidy(&bench.index, &BTreeSet::new(), other, NOW);
    assert!(!answers.is_going(question(1)));
}

#[test]
fn its_own_answer_is_the_one_with_its_words_from_this_device() {
    let look = Look {
        number: 1,
        thread: ThreadId::made_at(1),
        question: question(1),
        text: "Yes ".into(),
        own: own(),
        after: 3,
    };
    let answered = |id: QuestionId, answer: &str, device: DeviceId| {
        let event: Event = serde_json::from_value(json!({
            "seq": 4, "at_ms": 1, "kind": "answered", "id": id, "answer": answer, "device": device,
        }))
        .unwrap();
        look.read(&event.kind)
    };
    assert_eq!(answered(question(1), "Yes", own()), Some(Found::Its));
    assert_eq!(answered(question(1), "No", own()), Some(Found::Another));
    assert_eq!(
        answered(question(1), "Yes", gateway()),
        Some(Found::Another)
    );
    assert_eq!(answered(question(2), "Yes", own()), None);
}

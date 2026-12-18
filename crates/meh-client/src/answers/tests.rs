use super::*;
use crate::sidebar::tests::Bench;
use meh_link::api::ErrorCode;
use meh_proto::event::Event;
use serde_json::json;

const NOW: u64 = 1_797_300_000_000;
const LATER: u64 = NOW + LOOKS_BEFORE_IT_GIVES_BACK_MS;

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Home {
    fn new() -> Self {
        let name = format!("meh-answers-{}", ThreadId::made_at(NOW));
        let home = std::env::temp_dir().join(name);
        fs::create_dir_all(&home).unwrap();
        Self(home)
    }

    fn open(&self) -> Answers {
        Answers::open(file(&self.0), NOW)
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
fn one_that_never_got_there_is_back_at_once() {
    let home = Home::new();
    let mut answers = home.open();
    let number = answers.add(says(ThreadId::made_at(1), question(1), "Yes"), NOW);
    let unreachable = ClientError::Unreachable {
        address: "atlas".into(),
    };
    let notice = went(&mut answers, number, unreachable);
    let Some(Notice::Back(answer, Why::Failed { is_certain, .. })) = notice else {
        panic!("{notice:?}");
    };
    assert_eq!((answer.typed.as_deref(), is_certain), (Some("Yes"), true));
    assert!(!answers.is_going(question(1)) && !answers.waits(true));
    assert!(!file(&home.0).exists());
}

#[test]
fn one_nobody_heard_back_about_is_looked_for_before_its_words_are_back() {
    for (found, arrived) in [
        (Found::Its, true),
        (Found::Nothing, false),
        (Found::Another, false),
    ] {
        for error in [ClientError::Lost, refused()] {
            let home = Home::new();
            let mut answers = home.open();
            let number = answers.add(says(ThreadId::made_at(1), question(1), "Yes"), NOW);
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
    let number = answers.add(says(ThreadId::made_at(1), question(1), "Yes"), NOW);
    went(&mut answers, number, ClientError::Lost);
    assert_eq!(answers.gives_back(LATER - 1), []);
    let back = answers.gives_back(LATER);
    let [Notice::Back(_, Why::Failed { is_certain, .. })] = &back[..] else {
        panic!("{back:?}");
    };
    assert!(!is_certain);
    assert_eq!(answers.gives_back(LATER), [], "it's said once");
    assert!(!answers.is_going(question(1)) && answers.waits(true) && !answers.waits(false));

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
        let number = answers.add(says(thread, question(1), "Yes"), NOW);
        went(&mut answers, number, ClientError::Lost);
        answers.tidy(&bench.index, gateway(), NOW);
        assert_eq!(looks(&mut answers, NOW).len(), 1);
        let notice = answers.looked(number, Ok(Found::Nothing), NOW);
        let Some(Notice::Back(_, Why::Failed { is_certain, .. })) = notice else {
            panic!("{notice:?}");
        };
        assert!(!is_certain, "its worker may still be busy");
        assert_eq!(looks(&mut answers, NOW + TRIES_AFTER_MS[0]).len(), 1);

        let listed = bench.index.threads.get_mut(&thread).unwrap();
        listed.summary.question = None;
        answers.tidy(&bench.index, gateway(), NOW);
        assert_eq!(answers.looked(number, Ok(Found::Nothing), NOW), None);
        assert_eq!(looks(&mut answers, NOW).len(), 1, "that began before");
        let notice = answers.looked(number, Ok(found), NOW);
        assert_eq!(matches!(notice, Some(Notice::Arrived(_))), was_taken);
        assert!(!answers.waits(true));
        assert!(!file(&home.0).exists());
    }
}

#[test]
fn it_looks_less_and_less_often_until_the_gateway_is_back() {
    let home = Home::new();
    let mut answers = home.open();
    let number = answers.add(says(ThreadId::made_at(1), question(1), "Yes"), NOW);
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
    answers.is_back();
    assert_eq!(looks(&mut answers, now).len(), 1);
}

#[test]
fn an_answer_outlives_the_app_with_its_words() {
    let home = Home::new();
    let mut answers = home.open();
    let thread = ThreadId::made_at(1);
    answers.add(says(thread, question(1), "Yes"), NOW);
    let tapped = Writing {
        typed: None,
        ..says(thread, question(2), "No")
    };
    answers.add(tapped, NOW);
    let mut answers = home.open();
    assert!(answers.is_going(question(1)));
    assert!(
        !answers.is_going(question(2)),
        "a choice has no words to lose"
    );
    let back = answers.gives_back(LATER);
    assert!(matches!(&back[..], [Notice::Back(_, Why::Closed)]));
}

#[test]
fn what_becomes_of_one_answer_leaves_the_next_alone() {
    let home = Home::new();
    let mut answers = home.open();
    let thread = ThreadId::made_at(1);
    let first = answers.add(says(thread, question(1), "Yes"), NOW);
    let second = answers.add(says(thread, question(2), "No"), NOW);
    let notice = answers.went(first, Ok(()), ToString::to_string, NOW);
    assert!(matches!(notice, Some(Notice::Arrived(it)) if it.question == question(1)));
    assert!(answers.is_going(question(2)));
    assert!(
        home.open().is_going(question(2)),
        "its words are still kept"
    );
    let error = ClientError::Unreachable {
        address: "atlas".into(),
    };
    let notice = went(&mut answers, second, error);
    assert!(matches!(notice, Some(Notice::Back(it, _)) if it.text == "No"));
}

#[test]
fn one_that_arrived_is_on_its_way_until_the_list_says_so() {
    let home = Home::new();
    let mut answers = home.open();
    let mut bench = Bench::new();
    let asks = |summary: &mut meh_proto::thread::Summary| summary.question = Some(question(1));
    let thread = bench.thread("a", asks);
    let number = answers.add(says(thread, question(1), "Yes"), NOW);
    answers.went(number, Ok(()), ToString::to_string, NOW);
    assert!(!file(&home.0).exists());
    answers.tidy(&bench.index, gateway(), NOW);
    assert!(answers.on_its_way(thread).is_some());
    let listed = bench.index.threads.get_mut(&thread).unwrap();
    listed.summary.question = Some(question(2));
    answers.tidy(&bench.index, gateway(), NOW);
    assert!(answers.on_its_way(thread).is_none());
}

#[test]
fn an_answer_moves_with_its_thread_and_goes_when_thats_deleted() {
    let home = Home::new();
    let mut answers = home.open();
    let mut bench = Bench::new();
    let thread = bench.thread("a", |_| {});
    let number = answers.add(says(thread, question(1), "Yes"), NOW);
    went(&mut answers, number, ClientError::Lost);
    let other = DeviceId::made_at(9);
    assert_eq!(answers.looks(other, own(), NOW).len(), 0);
    answers.tidy(&bench.index, other, NOW);
    assert_eq!(answers.looks(other, own(), NOW).len(), 1);
    bench.index.threads.clear();
    answers.tidy(&bench.index, gateway(), NOW);
    assert!(answers.is_going(question(1)), "that's another gateway");
    answers.tidy(&bench.index, other, NOW);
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

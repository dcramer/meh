use super::*;
use crate::sidebar::tests::Bench;
use meh_link::api::ErrorCode;
use serde_json::json;

const NOW: u64 = 1_797_300_000_000;

struct Home(meh_testing::TestDir);

impl Home {
    fn new() -> Self {
        Self(meh_testing::TestDir::new())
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

fn question(number: u64) -> QuestionId {
    same(number)
}

fn says(thread: ThreadId, question: QuestionId, text: &str) -> Writing {
    Writing {
        gateway: gateway(),
        thread,
        question,
        text: text.into(),
        typed: Some(text.into()),
        origin: None,
    }
}

fn says_yes() -> Writing {
    says(ThreadId::made_at(1), question(1), "Yes")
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
    answers.went(number, Err(error), ToString::to_string, |_| Ok(()), NOW)
}

fn refused() -> ClientError {
    ClientError::Refused {
        code: ErrorCode::Refused,
        message: "nothing waits for that".into(),
    }
}

#[test]
fn one_that_never_got_there_waits_and_goes_again_when_the_gateway_is_back() {
    let home = Home::new();
    let mut answers = home.open();
    let number = goes(&mut answers, says(ThreadId::made_at(1), question(1), "Yes"));
    assert_eq!(went(&mut answers, number, unreachable()), None);
    assert!(answers.is_going(question(1)) && file(&home.0).exists());
    assert_eq!(sends(&mut answers, NOW), None, "it rests");
    answers.is_back();
    assert_eq!(sends(&mut answers, NOW), Some(number));
}

#[test]
fn one_for_the_wrong_gateway_is_back_at_once() {
    let home = Home::new();
    let mut answers = home.open();
    let number = goes(&mut answers, says(ThreadId::made_at(1), question(1), "Yes"));
    let address = "atlas".into();
    let notice = went(&mut answers, number, ClientError::WrongGateway { address });
    let Some(Notice::Back(answer, _)) = notice else {
        panic!("{notice:?}");
    };
    assert_eq!(answer.typed.as_deref(), Some("Yes"));
    assert!(!answers.is_going(question(1)) && !answers.is_waiting());
    assert!(!file(&home.0).exists());
}

#[test]
fn one_that_was_lost_on_the_way_goes_again_until_the_gateway_says_what_it_is() {
    for (says, arrived) in [(Ok(()), true), (Err(refused()), false)] {
        let home = Home::new();
        let mut answers = home.open();
        let number = goes(&mut answers, says_yes());
        let mut now = NOW;
        for wait in TRIES_AFTER_MS {
            let lost = Err(ClientError::Lost);
            assert_eq!(
                answers.went(number, lost, ToString::to_string, |_| Ok(()), now),
                None
            );
            assert_eq!(sends(&mut answers, now + wait - 1), None);
            now += wait;
            assert_eq!(sends(&mut answers, now), Some(number));
        }
        let notice = answers.went(number, says, ToString::to_string, |_| Ok(()), now);
        assert_eq!(matches!(notice, Some(Notice::Arrived(_))), arrived);
        assert_eq!(matches!(notice, Some(Notice::Back(..))), !arrived);
        assert!(!answers.is_waiting() && !file(&home.0).exists());
    }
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
    let going = answers.next(gateway(), NOW);
    let going: Vec<_> = going.into_iter().map(|(_, its)| its.answer).collect();
    assert_eq!(going, ["Yes", "No"]);
}

#[test]
fn words_an_older_app_gave_back_dont_go_again() {
    let home = Home::new();
    goes(&mut home.open(), says_yes());
    let kept = fs::read(file(&home.0)).unwrap();
    let mut kept: Vec<serde_json::Value> = serde_json::from_slice(&kept).unwrap();
    kept[0]["is_back"] = json!(true);
    fs::write(file(&home.0), serde_json::to_vec(&kept).unwrap()).unwrap();
    assert!(!home.open().is_going(question(1)));
}

#[test]
fn what_becomes_of_one_answer_leaves_the_next_alone() {
    let home = Home::new();
    let mut answers = home.open();
    let thread = ThreadId::made_at(1);
    let first = goes(&mut answers, says(thread, question(1), "Yes"));
    let second = goes(&mut answers, says(thread, question(2), "No"));
    let notice = answers.went(first, Ok(()), ToString::to_string, |_| Ok(()), NOW);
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
    answers.went(number, Ok(()), ToString::to_string, |_| Ok(()), NOW);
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
    answers.is_back();
    assert_eq!(answers.next(other, NOW), []);
    answers.tidy(&bench.index, &BTreeSet::new(), other, NOW);
    assert_eq!(answers.next(other, NOW).len(), 1);
    bench.index.threads.clear();
    answers.tidy(&bench.index, &BTreeSet::new(), gateway(), NOW);
    assert!(answers.is_going(question(1)), "that's another gateway");
    answers.tidy(&bench.index, &BTreeSet::new(), other, NOW);
    assert!(!answers.is_going(question(1)));
}

#[test]
fn an_answer_that_cant_go_back_to_its_draft_stays_and_goes_there_once() {
    let home = Home::new();
    let mut answers = home.open();
    let number = goes(&mut answers, says_yes());
    let is_refused = |answers: &mut Answers, unsaved: Result<(), String>| {
        answers.went(
            number,
            Err(refused()),
            ToString::to_string,
            |_| unsaved,
            NOW,
        )
    };
    let full = || Err("No space left".to_owned());
    assert_eq!(went(&mut answers, number, unreachable()), None);
    let notice = is_refused(&mut answers, full());
    assert_eq!(notice, Some(Notice::CantGoBack("No space left".into())));
    let notice = is_refused(&mut answers, full());
    assert_eq!(notice, None, "it says so once");
    let mut after_a_crash = home.open();
    let back = after_a_crash.all[0].back();
    after_a_crash.went_back(back);
    assert!(home.open().all.is_empty());
    let notice = is_refused(&mut answers, Ok(()));
    assert!(matches!(notice, Some(Notice::Back(..))));
}

use super::*;
use crate::{
    board::{Happened, tests::board},
    sidebar::tests::Bench as Threads,
};
use meh_link::{api::Hold, keys::DeviceKey};
use meh_testing::Pretend as _;

#[derive(Default)]
struct Page(Mutex<Vec<String>>);

impl View for Page {
    fn run(&self, script: &str) {
        self.0.lock().expect("calls").push(script.into());
    }
}

struct Bench {
    page: Conversation<Page>,
    board: Board,
    _came: UnboundedReceiver<Came>,
    happened: UnboundedReceiver<Happened>,
}

fn bench(threads: Threads) -> Bench {
    let own = Own {
        device: "computer",
        frames: "frames/".into(),
        is_rounded: false,
        before_a_shown_page: "<base>",
        traces: true,
    };
    let (page, came) = Conversation::new(Page::default(), own, Copies::default());
    let (board, happened) = board(threads);
    let mut bench = Bench {
        page,
        board,
        _came: came,
        happened,
    };
    bench.page.set_up("dark", 1., json!({}));
    bench
}

impl Bench {
    fn ready(&mut self) {
        let heard = self.page.heard(json!({"call": "ready"}), &mut self.board);
        assert_eq!(heard, None);
    }

    fn says(&mut self, said: Value) -> Option<Wants> {
        let mut said = said;
        (said["token"], said["thread"]) = (json!(self.page.token), json!(self.page.thread()));
        self.page.heard(said, &mut self.board)
    }

    fn comes(&mut self, what: What) {
        let opened = self.page.opened;
        self.page.came(Came { opened, what }, &self.board);
    }

    fn told(&self, method: &str) -> Vec<String> {
        let calls = std::mem::take(&mut *self.page.view().0.lock().expect("calls"));
        let call = format!("meh.{method}{}", if method.is_empty() { "" } else { "(" });
        calls
            .into_iter()
            .filter(|it| it.starts_with(&call))
            .collect()
    }

    fn shows(&mut self, thread: ThreadId, events: Vec<Event>) {
        self.page.open(&self.board, thread, None);
        let page = self.page_of(thread, events, None);
        self.comes(What::News(ThreadNews::Turns { page: page.into() }));
        self.comes(What::News(ThreadNews::CaughtUp));
        assert!(self.page.is_shown());
        self.told("");
    }

    fn page_of(&self, thread: ThreadId, events: Vec<Event>, before: Option<u64>) -> TurnPage {
        TurnPage {
            summary: self.board.index.threads[&thread].summary.clone(),
            turns: vec![turn_of(events)],
            before,
        }
    }

    fn lists(&mut self, thread: ThreadId, change: impl FnOnce(&mut Summary)) {
        self.board.index.beneath(|index| {
            change(&mut index.threads.get_mut(&thread).expect("it's there").summary);
        });
        self.page.shows(&self.board);
    }
}

fn event(seq: u64, kind: Value) -> Event {
    let mut event = kind;
    (event["seq"], event["at_ms"]) = (seq.into(), 0.into());
    serde_json::from_value(event).expect("an event")
}

fn shows_a_page(seq: u64) -> Event {
    let page = json!({"type": "resource", "uri": "meh://shown/a", "mime": "text/html", "data": {"text": "<p>hi"}});
    event(
        seq,
        json!({"kind": "shown", "by": "show", "content": [page]}),
    )
}

fn skips(seq: u64, last: u64) -> Event {
    event(seq, json!({"kind": "skipped", "last": last}))
}

fn turn_of(events: Vec<Event>) -> Turn {
    Turn {
        first: events.first().map_or(0, |event| event.seq),
        last: events.last().map_or(0, Event::last_seq),
        events,
    }
}

#[tokio::test]
async fn the_page_hears_when_the_composer_joins_it_and_again_when_it_loads() {
    let mut bench = bench(Threads::new());
    bench.page.set_inset(8., false);
    bench.ready();
    assert_eq!(bench.told("inset"), ["meh.inset(8.0,false)"]);
    bench.page.set_inset(0., true);
    bench.page.set_inset(0.2, true);
    assert_eq!(bench.told("inset"), ["meh.inset(0.0,true)"]);
    bench.ready();
    assert_eq!(bench.told("inset"), ["meh.inset(0.0,true)"]);
}

#[tokio::test]
async fn a_page_speaks_only_with_the_token_and_for_the_open_thread() {
    let mut threads = Threads::new();
    let [here, elsewhere] = ["a", "b"].map(|title| threads.thread(title, |_| {}));
    let mut bench = bench(threads);
    bench.page.open(&bench.board, here, None);
    let token = bench.page.token.clone();
    let mut presses = |token: &str, thread: ThreadId| {
        let said = json!({"call": "pressed", "token": token, "thread": thread});
        bench.page.heard(said, &mut bench.board)
    };
    assert_eq!(presses("guess", here), None);
    assert_eq!(presses(&token, elsewhere), None);
    assert_eq!(presses(&token, here), Some(Wants::Pressed));
}

#[tokio::test]
async fn what_was_asked_in_one_thread_isnt_told_in_the_next() {
    let mut threads = Threads::new();
    let [first, second] = ["a", "b"].map(|title| threads.thread(title, |_| {}));
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(first, vec![skips(1, 1)]);
    let opened = bench.page.opened;
    bench.shows(second, vec![skips(1, 1)]);
    let answers = || What::AppAnswered(7, Ok(json!({"a": 1})));
    let what = answers();
    bench.page.came(Came { opened, what }, &bench.board);
    assert_eq!(bench.told("appReply"), [] as [String; 0]);
    bench.comes(answers());
    bench.comes(What::AppAnswered(8, Err(ClientError::Lost)));
    let replies = [
        r#"meh.appReply(7,{"result":{"a":1}})"#,
        r#"meh.appReply(8,{"error":"can't reach atlas"})"#,
    ];
    assert_eq!(bench.told("appReply"), replies);
}

#[tokio::test]
async fn a_page_is_served_once_its_turn_is_loaded_or_unfolded() {
    let mut threads = Threads::new();
    let thread = threads.thread("Pages", |_| {});
    let mut bench = bench(threads);
    bench.page.open(&bench.board, thread, None);
    let has = |bench: &Bench, seq: u64| {
        let served = Arc::new(Mutex::new(None));
        let then = {
            let served = served.clone();
            move |page: Result<Framed, String>| *served.lock().expect("a page") = page.ok()
        };
        let path = format!("/{thread}/{seq}/0");
        bench.page.serves().frame(&path, |_| {}, then);
        let served = served.lock().expect("a page").take();
        served.is_some_and(|page| page.html == b"<base><p>hi" || page.html == b"<p>hi")
    };
    let newest = bench.page_of(thread, vec![skips(5, 7), shows_a_page(8)], Some(5));
    let page = Box::new(newest);
    bench.comes(What::News(ThreadNews::Turns { page }));
    assert!(has(&bench, 8) && !has(&bench, 6) && !has(&bench, 4));

    let older = bench.page_of(thread, vec![skips(1, 3), shows_a_page(4)], None);
    bench.comes(What::Older(Box::new(older)));
    assert!(has(&bench, 4) && !has(&bench, 6));

    let whole = vec![skips(5, 5), shows_a_page(6), skips(7, 7), shows_a_page(8)];
    bench.comes(What::Turn(5, Some(turn_of(whole))));
    assert!(has(&bench, 4) && has(&bench, 6) && has(&bench, 8));
}

#[tokio::test]
async fn a_thread_thats_about_to_start_says_so_when_only_the_list_knows() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |summary| summary.seq = 3);
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![skips(1, 3)]);
    bench.page.shows(&bench.board);
    assert_eq!(bench.told("summary"), [] as [String; 0], "nothing is new");
    let has_begun = |calls: &[String]| {
        let [call] = calls else { panic!("{calls:?}") };
        call.contains(r#""waiting_since_ms":7"#)
    };
    bench.lists(thread, |summary| summary.waiting_since_ms = Some(7));
    assert!(has_begun(&bench.told("summary")));
    bench.lists(thread, |summary| {
        (summary.seq, summary.waiting_since_ms) = (4, None);
    });
    assert_eq!(
        bench.told("summary"),
        [] as [String; 0],
        "its events come first"
    );
}

#[tokio::test]
async fn an_event_the_list_doesnt_have_yet_leaves_what_only_it_knew() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |summary| summary.seq = 3);
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![skips(1, 3)]);
    bench.lists(thread, |summary| summary.pretend("due", true));
    let is_starting = |calls: &[String]| {
        let [call] = calls else { panic!("{calls:?}") };
        call.contains(r#""is":"starting""#)
    };
    assert!(is_starting(&bench.told("summary")));
    let comes = |bench: &mut Bench, seq: u64, kind: Value| {
        let event = event(seq, kind);
        bench.comes(What::News(ThreadNews::Event { event }));
        bench.told("append")
    };
    let renamed = json!({"kind": "renamed", "title": "b"});
    assert!(is_starting(&comes(&mut bench, 4, renamed)));
    let started = json!({"kind": "turn_started"});
    assert!(!is_starting(&comes(&mut bench, 5, started)));
}

#[tokio::test]
async fn an_answer_goes_through_the_page_once() {
    let question = QuestionId::made_at(5);
    let mut threads = Threads::new();
    let thread = threads.thread("a", |summary| summary.question = Some(question));
    let mut bench = bench(threads);
    bench.ready();
    bench.page.open(&bench.board, thread, None);
    let loading = bench.page.reply(&bench.board, "1").unwrap_err();
    assert!(loading.contains("still loading"));
    bench.page.close();
    bench.shows(thread, vec![skips(1, 1)]);
    assert_eq!(bench.page.reply(&bench.board, "1"), Ok(()));
    assert_eq!(bench.told("reply"), [r#"meh.reply("1")"#]);
    let answer = json!({"call": "answer", "question": question, "text": "Yes", "typed": "1"});
    let typed = "1".into();
    let wants = bench.says(answer.clone());
    assert_eq!(wants, Some(Wants::Answers { question, typed }));
    let going = format!(r#"meh.answering({{"question":"{question}","text":"Yes"}})"#);
    assert_eq!(bench.told("answering"), std::slice::from_ref(&going));
    assert!(bench.page.reply(&bench.board, "1").is_err());
    assert_eq!(bench.told("reply"), [] as [String; 0]);
    assert_eq!(bench.says(answer), None, "it's on its way");
    bench.ready();
    assert_eq!(bench.told("answering"), [going], "a new page hears it");
}

#[tokio::test]
async fn a_choice_leaves_what_was_typed_alone() {
    let question = QuestionId::made_at(5);
    let mut threads = Threads::new();
    let thread = threads.thread("a", |summary| summary.question = Some(question));
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![skips(1, 1)]);
    assert_eq!(bench.page.reply(&bench.board, "a password"), Ok(()));
    let tapped = json!({"call": "answer", "question": question, "text": "Yes"});
    assert_eq!(bench.says(tapped), None);
    assert!(bench.board.answers().is_going(question));
}

#[tokio::test]
async fn an_answer_that_didnt_get_there_can_be_given_again() {
    let question = QuestionId::made_at(5);
    let mut threads = Threads::new();
    let thread = threads.thread("a", |summary| summary.question = Some(question));
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![skips(1, 1)]);
    let tapped = json!({"call": "answer", "question": question, "text": "Yes"});
    bench.says(tapped);
    bench.told("");
    let happened = bench.happened.recv().await.expect("it failed");
    bench.board.happened(happened);
    bench.page.shows(&bench.board);
    assert_eq!(bench.told("answering"), ["meh.answering(null)"]);
}

#[tokio::test]
async fn what_you_write_is_on_the_page_at_once_at_its_end() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![skips(1, 1)]);
    let content = vec![Block::text("Then this")];
    let id = bench.page.write(&mut bench.board, thread, content);
    assert!(id.is_some());
    let calls = bench.told("");
    let at = |method: &str| calls.iter().position(|call| call.starts_with(method));
    let (sending, latest) = (at("meh.sending("), at("meh.latest("));
    assert!(sending.is_some() && sending < latest, "{calls:?}");
    assert!(calls[sending.expect("it's there")].contains("Then this"));
}

#[tokio::test]
async fn a_new_thread_goes_on_once_its_worker_has_it_or_is_gone() {
    for gets_there in [true, false] {
        let mut threads = Threads::new();
        let thread = threads.thread("a", |summary| summary.seq = 0);
        let mut bench = bench(threads);
        bench.ready();
        bench.page.open(&bench.board, thread, None);
        assert_eq!(bench.told("load").len(), 1);
        assert_eq!(bench.page.has_started(), None);
        if gets_there {
            bench.lists(thread, |summary| summary.seq = 2);
            assert_eq!(bench.page.has_started(), Some(thread));
            assert_eq!(bench.page.has_started(), None, "it's said once");
        } else {
            let index = &mut bench.board.index;
            index.beneath(|index| index.threads.clear());
            bench.page.shows(&bench.board);
            assert_eq!(bench.page.waiting(), Waiting::Gone);
        }
    }
}

#[tokio::test]
async fn a_thread_that_was_here_is_shown_before_the_gateway_answers() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    let summary = bench.board.index.threads[&thread].summary.clone();
    let mut copy = Copy::starting(summary);
    copy.events.push(skips(1, 1));
    bench.page.copies = Copies::new(crate::copies::Limits {
        bytes: 1 << 20,
        ..Default::default()
    });
    bench.page.copies.keep(thread, &copy);
    bench.ready();
    bench.page.open(&bench.board, thread, None);
    assert_eq!(bench.told("load").len(), 1);
    assert_eq!(bench.page.waiting(), Waiting::Loading);
    bench.comes(What::News(ThreadNews::Offline));
    assert_eq!(bench.page.waiting(), Waiting::Offline);
    assert!(bench.page.is_shown(), "it can still be read");
    bench.comes(What::News(ThreadNews::Gone));
    assert!(!bench.page.is_shown());
}

#[tokio::test]
async fn what_came_before_its_computer_went_off_is_shown() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    bench.ready();
    bench.page.open(&bench.board, thread, None);
    let page = Box::new(bench.page_of(thread, vec![skips(1, 1)], None));
    bench.comes(What::News(ThreadNews::Turns { page }));
    assert!(!bench.page.is_shown());
    bench.comes(What::News(ThreadNews::Offline));
    assert_eq!(bench.told("load").len(), 1);
    assert!(bench.page.is_shown());
}

#[tokio::test]
async fn a_subthread_is_told_again_only_when_it_changed() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let child = threads.thread("b", |summary| summary.parent = Some(thread));
    let mut bench = bench(threads);
    bench.ready();
    bench.page.open(&bench.board, thread, None);
    assert_eq!(bench.told("subthreads").len(), 1);
    bench.page.shows(&bench.board);
    assert_eq!(bench.told("subthreads").len(), 0);
    let question = Some(QuestionId::made_at(5));
    bench.lists(child, |summary| summary.question = question);
    let told = bench.told("subthreads");
    assert_eq!(told.len(), 1);
    bench.ready();
    assert_eq!(bench.told("subthreads"), told, "a new page hears it all");
}

#[tokio::test]
async fn an_update_you_asked_for_shows_before_the_gateway_says_so() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let worker = threads.worker;
    threads.thread("b", |summary| summary.pretend("running", true));
    let device = json!({
        "name": "atlas", "kind": "computer", "key": DeviceKey::generate().public(),
    });
    let device = serde_json::from_value(device).expect("a device");
    threads.index.state.devices.insert(worker, device);
    let info = threads.index.workers.get_mut(&worker).expect("a worker");
    info.hold = Some(Hold {
        threads: [thread].into(),
        ..Hold::default()
    });
    let mut bench = bench(threads);
    bench.ready();
    bench.page.open(&bench.board, thread, None);
    assert!(bench.told("held")[0].contains(r#""by":"update""#));
    bench.page.set_updating([worker].into());
    bench.page.shows(&bench.board);
    assert!(bench.told("held")[0].contains(r#""by":"updating""#));
}

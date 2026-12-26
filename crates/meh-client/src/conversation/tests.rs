use super::*;
use crate::{
    board::{Happened, Stores, tests::board},
    crashes::{CRASH_WINDOW, MAX_CRASHES},
    link::says::Says,
    local::LocalStore,
    look::Theme,
    mock::{Mock, Pacing, Scenario},
    models::tests::model,
    sidebar::tests::Bench as Threads,
    tells::Platform,
};
use meh_link::{
    api::{ErrorCode, WorkerInfo, agents::ModelsOf},
    keys::DeviceKey,
};
use meh_proto::{
    event::{BackgroundTask, PullRequest},
    id::{BlobId, ProfileId},
    pr::{PrCard, PrId},
    thread::Summary,
};
use meh_testing::Pretend as _;
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};
use tokio::runtime::Handle;

#[derive(Default)]
struct Page(Mutex<Vec<String>>, AtomicUsize);

impl View for Page {
    fn run(&self, script: &str) {
        self.0.lock().expect("calls").push(script.into());
    }

    fn reload(&self) {
        self.1.fetch_add(1, Ordering::Relaxed);
    }
}

struct Bench {
    page: Conversation<Page>,
    board: Board,
    came: UnboundedReceiver<Came>,
    gates: Gates,
    asked: u64,
    _happened: UnboundedReceiver<Happened>,
}

fn bench(threads: Threads) -> Bench {
    let gates = Gates::default();
    let own = Own {
        host: Host {
            platform: Platform::Desktop,
            runs_pages: true,
        },
        frames: "frames/".into(),
        gates: gates.clone(),
        this_device: "this device",
        traces: true,
    };
    let (page, came) = Conversation::new(Page::default(), own, Copies::default());
    let (board, happened) = board(threads);
    let mut bench = Bench {
        page,
        board,
        came,
        gates,
        asked: 0,
        _happened: happened,
    };
    bench.is_in(around());
    bench
}

fn around() -> Around {
    Around {
        look: Look::of(Theme::System, true),
        pace: 1.,
        workers_here: BTreeSet::new(),
    }
}

impl Bench {
    fn ready(&mut self) {
        let heard = self.page.heard(json!({"call": "ready"}), &mut self.board);
        assert_eq!(heard, None);
    }

    fn reload_count(&self) -> usize {
        self.page.view().1.swap(0, Ordering::Relaxed)
    }

    fn says(&mut self, said: Value) -> Option<Wants> {
        let mut said = said;
        (said["token"], said["thread"]) = (json!(self.page.token), json!(self.page.thread()));
        self.page.heard(said, &mut self.board)
    }

    fn address(&mut self, of: Value) -> Option<String> {
        self.asked += 1;
        self.told_all();
        self.says(json!({"call": "frame", "id": self.asked, "of": of}));
        let [told] = self.told("frame").try_into().unwrap();
        assert_eq!(told["id"], self.asked);
        told["address"].as_str().map(str::to_owned)
    }

    fn serves(&self, address: &str) -> Option<Framed> {
        let served = Arc::new(Mutex::new(None));
        let then = {
            let served = served.clone();
            move |page: Result<Framed, String>| *served.lock().expect("a page") = page.ok()
        };
        let path = address.strip_prefix("frames").unwrap();
        self.page.serves().frame(path, then);
        served.lock().expect("a page").take()
    }

    fn comes(&mut self, what: What) {
        let opened = self.page.opened;
        self.page.came(Came { opened, what }, &self.board);
    }

    fn is_in(&mut self, around: Around) {
        self.page.set_up(&self.board, around);
    }

    fn told_all(&self) -> Vec<Value> {
        let scripts = std::mem::take(&mut *self.page.view().0.lock().expect("scripts"));
        let told = |script: String| {
            let told = script.strip_prefix("meh.hear(")?.strip_suffix(')')?;
            serde_json::from_str(told).ok()
        };
        let told = scripts.into_iter().map(told);
        told.collect::<Option<_>>().expect("all it's told is JSON")
    }

    fn told(&self, what: &str) -> Vec<Value> {
        let mut told = self.told_all();
        told.retain(|it| it["tell"] == what);
        told
    }

    fn shows(&mut self, thread: ThreadId, events: Vec<Event>) {
        self.page.open(&self.board, thread, None);
        let page = self.page_of(thread, events, None);
        self.comes(What::News(ThreadNews::Turns { page: page.into() }));
        self.comes(What::News(ThreadNews::CaughtUp));
        assert!(self.page.is_shown());
        self.told_all();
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
            let listed = index.threads.get_mut(&thread);
            listed.expect("it's there").changes(change);
        });
        self.page.shows(&self.board);
    }
}

fn has_device(threads: &mut Threads, id: DeviceId, name: &str) {
    let device = json!({
        "name": name, "kind": "computer", "key": DeviceKey::generate().public(),
    });
    let device = serde_json::from_value(device).expect("a device");
    threads.index.state.devices.insert(id, device);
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

fn shows_an_app(seq: u64, domain: &str) -> Event {
    shows_an_app_of(seq, domain, &json!({"text": "<p>hi"}))
}

fn shows_an_app_of(seq: u64, domain: &str, html: &Value) -> Event {
    let app = json!({
        "type": "app", "server": "board", "uri": "ui://board/a", "html": html,
        "domains": [domain], "input": null, "result": null,
    });
    event(
        seq,
        json!({"kind": "shown", "by": "show", "content": [app]}),
    )
}

fn card(seq: u64) -> Value {
    json!({"is": "card", "at": {"seq": seq, "index": 0}})
}

fn skips(seq: u64, last: u64) -> Event {
    event(seq, json!({"kind": "skipped", "last": last}))
}

fn turn_of(events: Vec<Event>) -> Turn {
    Turn {
        first: events.first().map_or(0, |event| event.seq),
        last: events.last().map_or(0, Event::last_seq),
        events,
        checked_out: None,
    }
}

#[tokio::test]
async fn the_page_hears_when_the_composer_joins_it_and_again_when_it_loads() {
    let inset =
        |bottom: f32, joined: bool| json!({"tell": "inset", "bottom": bottom, "joined": joined});
    let mut bench = bench(Threads::new());
    bench.page.set_inset(8., false);
    bench.ready();
    assert_eq!(bench.told("inset"), [inset(8., false)]);
    bench.page.set_inset(0., true);
    bench.page.set_inset(0.2, true);
    assert_eq!(bench.told("inset"), [inset(0., true)]);
    bench.ready();
    assert_eq!(bench.told("inset"), [inset(0., true)]);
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
    let page = bench.page.page_generation;
    let answers = || What::AppAnswered(AppCall { page, id: 7 }, Ok(json!({"a": 1})));
    let what = answers();
    bench.page.came(Came { opened, what }, &bench.board);
    assert_eq!(bench.told("appReply"), [] as [Value; 0]);
    bench.comes(answers());
    let lost = Err(ClientError::Lost);
    bench.comes(What::AppAnswered(AppCall { page, id: 8 }, lost));
    let replies = [
        json!({"tell": "appReply", "id": 7, "reply": {"result": {"a": 1}}}),
        json!({"tell": "appReply", "id": 8, "reply": {"error": "can't reach atlas"}}),
    ];
    assert_eq!(bench.told("appReply"), replies);
}

#[tokio::test]
async fn a_page_is_served_once_its_turn_is_loaded_or_unfolded() {
    let mut threads = Threads::new();
    let thread = threads.thread("Pages", |_| {});
    let mut bench = bench(threads);
    bench.page.open(&bench.board, thread, None);
    bench.ready();
    let has = |bench: &mut Bench, seq: u64| {
        let address = bench.address(card(seq)).unwrap();
        let served = bench.serves(&address);
        served.is_some_and(|page| page.html.ends_with(b"<p>hi"))
    };
    let newest = bench.page_of(thread, vec![skips(5, 7), shows_a_page(8)], Some(5));
    let page = Box::new(newest);
    bench.comes(What::News(ThreadNews::Turns { page }));
    assert!(has(&mut bench, 8) && !has(&mut bench, 6) && !has(&mut bench, 4));

    let older = bench.page_of(thread, vec![skips(1, 3), shows_a_page(4)], None);
    bench.comes(What::Older(Box::new(older)));
    assert!(has(&mut bench, 4) && !has(&mut bench, 6));

    let whole = vec![skips(5, 5), shows_a_page(6), skips(7, 7), shows_a_page(8)];
    bench.comes(What::Turn(5, Some(turn_of(whole))));
    assert!(has(&mut bench, 4) && has(&mut bench, 6) && has(&mut bench, 8));
}

#[tokio::test]
async fn whats_drawn_in_3d_is_drawn_by_a_page_of_our_own() {
    let mut threads = Threads::new();
    let thread = threads.thread("Models", |_| {});
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![shows_a_page(1)]);
    bench.page.cannot_run_pages();
    let address = bench.address(json!({"is": "model"})).unwrap();
    let page = bench.serves(&address).unwrap();
    assert_eq!(page.html, meh_pages::MODEL_VIEWER.as_bytes());
    assert!(page.policy.contains("connect-src 'none'"));
    assert_eq!(bench.address(card(1)), None);
}

#[tokio::test]
async fn a_frame_gets_its_page_once_and_no_other_page_after_it() {
    let mut threads = Threads::new();
    let [first, second] = ["a", "b"].map(|title| threads.thread(title, |_| {}));
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(first, vec![shows_a_page(1), shows_a_page(2)]);
    let [one, other, gone] = [1, 2, 2].map(|seq| bench.address(card(seq)).unwrap());
    assert!(one != other && other != gone);
    bench.says(json!({"call": "leaveFrame", "id": bench.asked}));
    let is_its = |page: Option<Framed>| page.is_some_and(|page| page.html.ends_with(b"<p>hi"));
    assert!(is_its(bench.serves(&one)));
    for spent in [&one, &gone, &format!("frames/{first}/2/0")] {
        assert!(!is_its(bench.serves(spent)), "{spent}");
    }
    bench.ready();
    assert!(!is_its(bench.serves(&other)), "the page began again");
    let late = bench.address(card(1)).unwrap();
    bench.shows(second, vec![shows_a_page(1)]);
    assert!(!is_its(bench.serves(&late)), "it's another thread's");
}

#[tokio::test]
async fn a_domain_is_open_while_a_page_that_named_it_is_there() {
    let mut threads = Threads::new();
    let [first, second] = ["a", "b"].map(|title| threads.thread(title, |_| {}));
    let mut bench = bench(threads);
    bench.ready();
    let named = "https://site.dev";
    let file = json!({"blob": {"id": BlobId::made_at(1), "bytes": 9}});
    let shows = || {
        let isnt_here = shows_an_app_of(3, named, &file);
        vec![shows_a_page(1), shows_an_app(2, named), isnt_here]
    };
    bench.shows(first, shows());
    let is_open = |bench: &Bench| bench.gates.is_open("site.dev", 443);
    let opens = |bench: &mut Bench, seq| {
        let address = bench.address(card(seq)).unwrap();
        bench.serves(&address).unwrap();
        bench.asked
    };
    opens(&mut bench, 1);
    assert!(!is_open(&bench), "nothing named it");
    let address = bench.address(card(3)).unwrap();
    assert!(bench.serves(&address).is_none());
    assert!(!is_open(&bench), "the page that named it isn't here");
    let app = opens(&mut bench, 2);
    assert!(is_open(&bench));
    bench.says(json!({"call": "leaveFrame", "id": app}));
    assert!(!is_open(&bench), "its page left");
    opens(&mut bench, 2);
    bench.ready();
    assert!(!is_open(&bench), "the page began again");
    opens(&mut bench, 2);
    bench.shows(second, shows());
    assert!(!is_open(&bench), "its thread was closed");
    opens(&mut bench, 2);
    bench.page.close();
    assert!(!is_open(&bench), "nothing is open");
    bench.shows(first, shows());
    opens(&mut bench, 2);
    assert!(is_open(&bench));
    let gates = bench.gates.clone();
    drop(bench);
    assert!(!gates.is_open("site.dev", 443), "the conversation is gone");
}

#[tokio::test]
async fn what_only_the_list_knows_shows_but_never_before_its_events() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |summary| summary.seq = 3);
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![skips(1, 3)]);
    bench.page.shows(&bench.board);
    assert_eq!(bench.told("summary"), [] as [Value; 0], "nothing is new");
    bench.lists(thread, |summary| summary.title = "b".into());
    let [told] = bench.told("summary").try_into().unwrap();
    assert_eq!(told["summary"]["title"], "b");
    bench.lists(thread, |summary| {
        (summary.seq, summary.title) = (4, "c".into());
    });
    assert_eq!(
        bench.told("summary"),
        [] as [Value; 0],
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
    bench.lists(thread, |summary| summary.title = "b".into());
    let title = |told: &[Value]| {
        let [told] = told else { panic!("{told:?}") };
        told["summary"]["title"].clone()
    };
    assert_eq!(title(&bench.told("summary")), "b", "it was renamed here");
    let comes = |bench: &mut Bench, seq: u64, kind: Value| {
        let event = event(seq, kind);
        bench.comes(What::News(ThreadNews::Event { event }));
        bench.told("append")
    };
    let started = json!({"kind": "turn_started"});
    assert_eq!(title(&comes(&mut bench, 4, started)), "b");
    let renamed = json!({"kind": "renamed", "title": "c"});
    assert_eq!(title(&comes(&mut bench, 5, renamed)), "c");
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
    assert_eq!(bench.told("reply"), [json!({"tell": "reply", "text": "1"})]);
    let answer = json!({"call": "answer", "question": question, "text": "Yes", "typed": "1"});
    let typed = "1".into();
    let wants = bench.says(answer.clone());
    assert_eq!(wants, Some(Wants::Answers { question, typed }));
    let waits = json!({"question": question, "text": "Yes", "waits": "Waiting for atlas"});
    let going = json!({"tell": "answering", "answer": waits});
    assert_eq!(bench.told("answering"), std::slice::from_ref(&going));
    assert!(bench.page.reply(&bench.board, "1").is_err());
    assert_eq!(bench.told("reply"), [] as [String; 0]);
    assert_eq!(bench.says(answer), None, "it's on its way");
    bench.ready();
    assert_eq!(bench.told("answering"), [going], "a new page hears it");
}

#[tokio::test]
async fn a_dismissed_question_is_gone_from_the_page_before_its_device_hears() {
    let question = QuestionId::made_at(5);
    let mut threads = Threads::new();
    let thread = threads.thread("a", |summary| summary.question = Some(question));
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![skips(1, 1)]);
    let dismisses = json!({"call": "dismissQuestion", "question": question});
    assert_eq!(bench.says(dismisses), None);
    let told = bench.told("summary");
    assert_eq!(told.len(), 1);
    assert_eq!(told[0]["summary"]["asks_nothing"], true);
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
async fn what_you_write_is_on_the_page_at_once_at_its_end() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![skips(1, 1)]);
    let content = vec![Block::text("Then this")];
    let id = bench.page.write(&mut bench.board, thread, content);
    assert!(id.is_some());
    let told = bench.told_all();
    let at = |what: &str| told.iter().position(|it| it["tell"] == what);
    let (sending, latest) = (at("sending"), at("latest"));
    assert!(sending.is_some() && sending < latest, "{told:?}");
    let messages = &told[sending.expect("it's there")]["messages"];
    assert_eq!(messages[0]["content"][0]["text"], "Then this");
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
async fn a_turn_that_runs_is_still_here_when_the_app_starts_again_without_a_gateway() {
    let folder = meh_testing::Folder::new();
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    let local = LocalStore::open(&folder);
    bench.page.copies = Copies::on(&local);
    bench.ready();
    bench.lists(thread, |summary| {
        summary.pretend("running", true);
        summary.seq = 5;
    });
    bench.shows(thread, vec![skips(4, 5)]);
    let said = |seq| Event {
        seq,
        at_ms: seq,
        kind: EventKind::note(format!("Step {seq}")),
    };
    for seq in 6..=8 {
        let event = said(seq);
        bench.comes(What::News(ThreadNews::Event { event }));
    }
    let older = bench.page_of(thread, vec![skips(1, 3)], None);
    bench.comes(What::Older(Box::new(older)));
    let whole = bench.page.read(Clone::clone).unwrap();
    assert_eq!(whole.events.len(), 5);
    local.waits();

    let again = Copies::on(&LocalStore::open(&folder));
    assert_eq!(
        again.open(thread).0,
        Some(whole),
        "nothing was closed first"
    );
}

#[tokio::test]
async fn an_open_thread_is_saved_again_once_its_own_gateway_lets_the_device_back_in() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    bench.ready();
    bench.lists(thread, |summary| summary.seq = 5);
    bench.shows(thread, vec![skips(1, 5)]);
    let kept = |bench: &Bench| bench.page.copies.open(thread).0.map(|copy| copy.seq());
    assert_eq!(kept(&bench), Some(5));
    bench.page.copies.is_cleared();
    assert_eq!(kept(&bench), None);

    let own = bench.board.link.take();
    let mock = Mock::new(Scenario::Typical, Pacing::Instant);
    bench.board.link = Some(mock.link(Handle::current()));
    bench.comes(What::News(ThreadNews::CaughtUp));
    assert_eq!(kept(&bench), None, "that's another gateway's");
    bench.board.link = own;
    bench.comes(What::News(ThreadNews::CaughtUp));
    assert_eq!(kept(&bench), Some(5));
}

#[tokio::test(start_paused = true)]
async fn older_messages_that_didnt_come_are_asked_for_again_until_they_do() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    bench.ready();
    bench.lists(thread, |summary| summary.seq = 5);
    bench.page.open(&bench.board, thread, None);
    let says = Arc::new(Says::default());
    bench.page.lock().link = Some(says.link());
    says.will_say(Err(ClientError::Lost));
    says.will_say(Err(ClientError::Lost));
    let older = bench.page_of(thread, vec![skips(1, 3)], None);
    says.will_say(Ok(serde_json::to_value(older).unwrap()));

    let newest = bench.page_of(thread, vec![skips(4, 5)], Some(4));
    bench.comes(What::News(ThreadNews::Turns {
        page: newest.into(),
    }));
    bench.comes(What::News(ThreadNews::CaughtUp));
    let came = loop {
        let comes = tokio::time::timeout(Duration::from_secs(60), bench.came.recv());
        let came = comes.await.expect("it's asked for again").unwrap();
        if matches!(came.what, What::Older(_)) {
            break came;
        }
    };
    bench.page.came(came, &bench.board);
    assert_eq!(bench.page.read(Copy::before), Some(None), "all of it");
    assert_eq!(says.asked().len(), 3);
}

#[tokio::test(start_paused = true)]
async fn older_messages_arent_asked_for_again_when_refused_or_once_you_left() {
    let refused = || ClientError::Refused {
        code: ErrorCode::NoThread,
        message: "It's gone".into(),
    };
    for (why, leaves, asked) in [(refused(), false, 1), (ClientError::Lost, true, 1)] {
        let mut threads = Threads::new();
        let thread = threads.thread("a", |_| {});
        let mut bench = bench(threads);
        bench.ready();
        bench.page.open(&bench.board, thread, None);
        let says = Arc::new(Says::default());
        bench.page.lock().link = Some(says.link());
        says.will_say(Err(why));
        let newest = bench.page_of(thread, vec![skips(4, 5)], Some(4));
        bench.comes(What::News(ThreadNews::Turns {
            page: newest.into(),
        }));
        bench.comes(What::News(ThreadNews::CaughtUp));
        tokio::time::sleep(Duration::from_millis(500)).await;
        if leaves {
            bench.page.close();
        }
        tokio::time::sleep(Duration::from_secs(300)).await;
        assert_eq!(says.asked().len(), asked);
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
    bench.page.copies.open(thread).1.closes(Some(copy));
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
async fn the_page_hears_from_the_gateway_that_a_running_threads_device_is_offline() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |summary| summary.pretend("running", true));
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![skips(1, 1)]);
    bench.board.index.beneath(|index| {
        let listed = index.threads.get_mut(&thread).unwrap();
        listed.status.is_away = true;
        let worker = listed.worker;
        let info = index.workers.get_mut(&worker).unwrap();
        (info.online, info.gone_ms) = (false, Some(9_000));
    });
    bench.page.shows(&bench.board);
    let told = bench.told("summary");
    assert_eq!(told.len(), 1);
    assert_eq!(told[0]["summary"]["away_since_ms"], 9_000);
}

#[tokio::test]
async fn a_thread_stands_still_and_says_why_until_the_gateway_is_back() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |summary| summary.pretend("running", true));
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![skips(1, 1)]);
    let cut_off = OutOfReach {
        says: "Can't reach atlas".to_owned(),
        since_ms: 7_000,
    };
    for now in [Some(cut_off.clone()), Some(cut_off), None] {
        bench.page.stands_still(now);
        bench.page.shows(&bench.board);
    }
    let told = bench.told("summary").into_iter();
    let told: Vec<_> = told
        .map(|mut told| {
            let summary = &mut told["summary"];
            (summary["away_since_ms"].take(), summary["cut_off"].take())
        })
        .collect();
    let cut_off = json!({"says": "Can't reach atlas", "since_ms": 7_000});
    let still = (Value::Null, cut_off);
    assert_eq!(told, [still, (Value::Null, Value::Null)]);
}

#[tokio::test]
async fn the_page_hears_from_the_gateway_that_a_turn_is_about_to_start_until_it_does() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![skips(1, 1)]);
    for does in [Does::Starting, Does::Turn] {
        bench.board.index.beneath(|index| {
            index.threads.get_mut(&thread).unwrap().status.does = does;
        });
        bench.page.shows(&bench.board);
    }
    let told = bench.told("summary").into_iter();
    let told: Vec<_> = told
        .map(|told| told["summary"]["is_about_to_start"].clone())
        .collect();
    assert_eq!(told, [true, false]);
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
async fn what_a_command_printed_is_there_until_its_over_or_you_leave() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![]);
    let prints = |task: &str| {
        let live = Live::Background {
            task: task.into(),
            command: "npm test".into(),
            output: "ok".into(),
            last_output_ms: Some(1),
        };
        What::News(ThreadNews::Live { live })
    };
    bench.comes(prints("one"));
    bench.comes(prints("two"));
    let told = bench.told_all();
    let tasks: Vec<_> = told.iter().filter(|it| it["tell"] == "printed").collect();
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0]["printed"]["command"], "npm test");
    assert_eq!(tasks[0]["printed"]["output"], "ok");
    assert!(told.iter().all(|it| it["tell"] != "live"), "it's told once");
    bench.ready();
    let again = bench.told_all();
    let again = again.iter().filter(|it| it["tell"] == "printed").count();
    assert_eq!(again, 2, "a new page hears it all");
    let event = Event {
        seq: 2,
        at_ms: 2,
        kind: EventKind::Background {
            tasks: vec![BackgroundTask {
                id: "two".into(),
                subject: "Run the tests".into(),
                since_ms: None,
                is_left: false,
                helper: None,
            }],
        },
    };
    let works = |task: &str| {
        let (task, workflow) = (task.into(), meh_proto::event::samples::workflow());
        let live = Live::Workflow { task, workflow };
        What::News(ThreadNews::Live { live })
    };
    bench.comes(works("one"));
    bench.comes(works("two"));
    bench.ready();
    let told = bench.told("workflow");
    assert_eq!(told[0]["progress"]["count"], "2 of 4 done");
    bench.comes(What::News(ThreadNews::Event { event }));
    assert!(bench.page.workflow("one").is_none());
    assert!(bench.page.workflow("two").is_some());
    assert!(bench.page.printed("one").is_none());
    let printed = bench.page.printed("two").unwrap();
    assert_eq!(
        (printed.command.as_deref(), printed.output.as_str()),
        (Some("npm test"), "ok")
    );
    bench.page.close();
    assert!(bench.page.printed("two").is_none());
    assert!(bench.page.workflow("two").is_none());
}

#[tokio::test]
async fn a_new_page_hears_the_start_first_and_then_what_it_shows() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![skips(1, 1)]);
    bench.ready();
    let told = bench.told_all();
    let host = json!({"platform": "desktop", "runsPages": true});
    assert_eq!(
        (&told[0]["tell"], &told[0]["host"]),
        (&json!("start"), &host)
    );
    assert_eq!(told.last().expect("it hears more")["tell"], "load");
}

#[tokio::test]
async fn live_status_replayed_before_page_is_ready_still_shows_on_load() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    bench.page.open(&bench.board, thread, None);
    let page = bench.page_of(thread, vec![], None);
    bench.comes(What::News(ThreadNews::Turns { page: page.into() }));
    bench.comes(What::News(ThreadNews::CaughtUp));
    bench.comes(What::News(ThreadNews::Live {
        live: Live::Thinking {
            summary: Some("Checking the tests".into()),
        },
    }));
    bench.ready();
    let told = bench.told_all();
    let load_at = told.iter().position(|it| it["tell"] == "load").unwrap();
    let live_at = told
        .iter()
        .position(|it| {
            it["tell"] == "live"
                && it["live"]["live"] == "thinking"
                && it["live"]["summary"] == "Checking the tests"
        })
        .expect("live status restored on load");
    assert!(load_at < live_at, "{told:?}");
}

#[tokio::test]
async fn reconnecting_with_turns_clears_stale_live_status() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![]);
    bench.comes(What::News(ThreadNews::Live {
        live: Live::Trouble {
            text: "Retrying".into(),
        },
    }));
    bench.told_all();
    bench.comes(What::News(ThreadNews::Offline));
    let page = bench.page_of(thread, vec![], None);
    bench.comes(What::News(ThreadNews::Turns { page: page.into() }));
    bench.comes(What::News(ThreadNews::CaughtUp));
    let told = bench.told_all();
    assert!(told.iter().any(|it| it["tell"] == "load"), "{told:?}");
    assert!(
        told.iter().all(|it| it["tell"] != "live"),
        "stale warning must not return: {told:?}"
    );
}

#[tokio::test]
async fn a_new_page_hears_that_no_page_can_run() {
    let mut threads = Threads::new();
    threads.thread("a", |_| {});
    let mut bench = bench(threads);
    bench.page.cannot_run_pages();
    bench.ready();
    let told = bench.told_all();
    assert_eq!(told[0]["host"]["runsPages"], false);
}

#[tokio::test]
async fn a_page_hears_only_what_changed_around_it() {
    let mut bench = bench(Threads::new());
    bench.ready();
    bench.told_all();
    bench.is_in(around());
    assert_eq!(bench.told_all(), [] as [Value; 0]);
    let look = Look::of(Theme::System, false);
    bench.is_in(Around { look, ..around() });
    let light = json!({"tell": "look", "look": look});
    assert_eq!(bench.told_all(), [light]);
    let of = ProfileId::made_at(1);
    let models = ModelsOf {
        all: vec![model("Opus")],
        ..ModelsOf::default()
    };
    bench
        .board
        .index
        .beneath(|index| index.models.insert(of, models));
    bench.is_in(Around { look, ..around() });
    let [names] = &bench.told_all()[..] else {
        panic!("it hears the names once");
    };
    assert_eq!(
        names["names"]["models"],
        json!({of.to_string(): {"opus": "Opus"}})
    );
}

#[tokio::test]
async fn a_picture_of_another_thread_is_never_asked_of_the_open_one() {
    let mut threads = Threads::new();
    let [open, other] = ["a", "b"].map(|title| threads.thread(title, |_| {}));
    let mut bench = bench(threads);
    bench.ready();
    bench.page.open(&bench.board, open, None);
    let answer = |of: ThreadId| {
        let served = Arc::new(Mutex::new(None));
        let hears = served.clone();
        let path = format!("/blob/{of}/{}", BlobId::made_at(1));
        bench.page.serves().media(&path, move |found| {
            *hears.lock().expect("an answer") = Some(found);
        });
        served.lock().expect("an answer").take()
    };
    assert!(matches!(answer(other), Some(Err(NotShown::NotNow(_)))));
    assert_eq!(answer(open), None, "it's asked of its device");
}

#[tokio::test]
async fn a_page_knows_which_computer_its_thread_is_on_unless_thats_here() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let worker = threads.worker;
    has_device(&mut threads, worker, "linux-02");
    let mut bench = bench(threads);
    bench.ready();
    let named = |bench: &Bench| {
        let told = bench.told("computer");
        let told = told.last().cloned();
        told.map(|told| (told["name"].clone(), told["isOffline"] == true))
    };
    let not_named = Some((Value::Null, false));
    assert_eq!(named(&bench), not_named, "no thread is open");
    bench.page.open(&bench.board, thread, None);
    let here = |is_offline| Some((json!("linux-02"), is_offline));
    assert_eq!(named(&bench), here(false));
    bench.board.index.beneath(|index| {
        let info = index.workers.get_mut(&worker);
        info.expect("it's there").online = false;
    });
    bench.page.shows(&bench.board);
    assert_eq!(named(&bench), here(true));
    let workers_here = BTreeSet::from([worker]);
    bench.is_in(Around {
        workers_here,
        ..around()
    });
    assert_eq!(named(&bench), not_named);
}

#[tokio::test]
async fn this_device_goes_by_that_and_others_by_their_name() {
    let mut threads = Threads::new();
    let other = threads.worker;
    has_device(&mut threads, other, "linux-02");
    let mut bench = bench(threads);
    let link = bench.board.link.as_ref().expect("a link");
    let own = link.paired().device;
    bench.board.index.beneath(|index| {
        let mut device = index.state.devices[&other].clone();
        device.name = "macbook".into();
        index.state.devices.insert(own, device);
    });
    bench.is_in(around());
    bench.ready();
    let devices = &bench.told("start")[0]["names"]["devices"];
    let expected = json!({own.to_string(): "this device", other.to_string(): "linux-02"});
    assert_eq!(devices, &expected);
}

fn files_in(folder: &Path) -> Vec<PathBuf> {
    let all = folder.read_dir().unwrap().map(|one| one.unwrap().path());
    let files = all.flat_map(|path| match path.is_dir() {
        true => files_in(&path),
        false => vec![path],
    });
    files.collect()
}

#[tokio::test]
async fn a_key_you_type_is_only_in_its_request_and_the_page_hears_how_it_went() {
    let value = "sk_test_client_e83c4";
    let request = SecretRequestId::made_at(5);
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    let folder = meh_testing::Folder::new();
    let index = std::mem::take(&mut bench.board.index);
    let link = bench.board.link.clone();
    let (mut board, _happened) = Board::new(Stores::open(&folder).unwrap());
    (board.index, board.link) = (index, link);
    bench.board = board;
    bench.ready();
    bench.shows(thread, vec![skips(1, 1)]);
    let give = json!({"call": "giveSecret", "request": request, "value": value});
    let read = |said: &Value| serde_json::from_value::<Said>(said.clone());
    assert!(said::decides(&give));
    assert!(!format!("{:?}", read(&give).unwrap()).contains(value));
    let odd = json!({"call": "giveSecret", "request": 5, "value": value});
    let why = read(&odd).unwrap_err().to_string();
    assert!(!why.contains(value), "{why}");
    assert_eq!(bench.says(give), None);
    let beside = vec![Block::text("Use the test account")];
    bench.page.write(&mut bench.board, thread, beside).unwrap();
    bench.comes(What::SecretTold(request, Err(ClientError::Lost)));
    bench.comes(What::SecretTold(request, Ok(())));
    let told = [json!("can't reach atlas"), Value::Null];
    let told = told.map(|error| json!({"tell": "secretTold", "request": request, "error": error}));
    let all = bench.told_all();
    assert!(!json!(all).to_string().contains(value));
    assert_eq!(all[all.len() - 2..], told);
    let kept = files_in(&folder);
    assert!(!kept.is_empty());
    for file in kept {
        let kept = std::fs::read(&file).unwrap();
        assert!(!String::from_utf8_lossy(&kept).contains(value), "{file:?}");
    }
}

#[tokio::test]
async fn one_block_shows_from_what_is_known_or_once_it_comes_or_says_why_not() {
    let thread = ThreadId::made_at(1);
    let at = |index| BlockRef { seq: 4, index };
    let mock = Mock::new(Scenario::Typical, Pacing::Instant);
    let link = mock.link(Handle::current());
    let opens = |index, known| {
        let mut bench = bench(Threads::new());
        bench.page.open_only(&link, thread, at(index), known);
        bench
    };
    let known = opens(0, Some(shows_a_page(4)));
    assert!(known.page.shows_only_one());
    assert_eq!(known.page.cant_show(), None);

    let comes = |items| Ok(EventList { items, next: None });
    let answers = |index, answer| {
        let mut bench = opens(index, None);
        assert!(!bench.page.shows_only_one() && bench.page.cant_show().is_none());
        bench.comes(What::Only(at(index), answer));
        let why = bench.page.cant_show().map(str::to_owned);
        assert_eq!(bench.page.shows_only_one(), why.is_none());
        why
    };
    assert_eq!(answers(0, comes(vec![shows_a_page(4)])), None);
    for (index, items) in [
        (0, vec![]),
        (0, vec![shows_a_page(5)]),
        (3, vec![shows_a_page(4)]),
    ] {
        assert_eq!(answers(index, comes(items)).as_deref(), Some(GONE));
    }
    let (code, message) = (ErrorCode::Offline, "atlas is offline".to_owned());
    let refused = Err(ClientError::Refused { code, message });
    assert_eq!(answers(0, refused).as_deref(), Some("atlas is offline"));
}

#[tokio::test]
async fn an_attachment_thats_open_goes_when_its_thread_expires_unless_it_was_pasted() {
    for (uri, stays) in [("file:///pasted.txt", true), ("file:///report.csv", false)] {
        let mut threads = Threads::new();
        let thread = threads.thread("a", |_| {});
        let mut bench = bench(threads);
        let mock = Mock::new(Scenario::Typical, Pacing::Instant);
        let link = mock.link(Handle::current());
        let block =
            json!({"type": "resource", "uri": uri, "mime": "text/plain", "data": {"text": "a"}});
        let shown = event(
            4,
            json!({"kind": "user_message", "id": MessageId::made_at(1), "content": [block]}),
        );
        let at = BlockRef { seq: 4, index: 0 };
        bench.page.open_only(&link, thread, at, Some(shown));
        bench.ready();
        bench.is_in(around());
        assert!(!bench.page.went_with_its_thread());
        bench.told_all();

        bench.lists(thread, |summary| summary.expired_at_ms = Some(1));
        bench.is_in(around());
        bench.is_in(around());
        let told = bench.told("only");
        assert_eq!(told.len(), 1, "once");
        assert_eq!(told[0]["hasExpired"], true);
        assert_eq!(bench.page.went_with_its_thread(), !stays, "{uri}");
    }
}

#[tokio::test]
async fn a_stop_sends_whats_waiting_only_in_the_thread_whose_messages_wait() {
    let mut threads = Threads::new();
    let [here, elsewhere] = ["a", "b"].map(|title| threads.thread(title, |_| {}));
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(here, vec![skips(1, 1)]);
    for goes in [false, true, false] {
        bench.says(json!({"call": "queues", "on": true, "goes": goes}));
        let stops = bench.page.stops(here);
        assert_eq!(stops, (!goes).then_some(StopThread { thread: here }));
        assert_eq!(bench.told("sendNow").len(), usize::from(goes));
        let stops = bench.page.stops(elsewhere);
        assert_eq!(stops, Some(StopThread { thread: elsewhere }));
    }
}

#[tokio::test]
async fn the_page_hears_who_is_out_of_reach_and_nothing_once_its_back() {
    let mut threads = Threads::new();
    let worker = threads.worker;
    has_device(&mut threads, worker, "linux-02");
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![skips(1, 1)]);
    let mut is = |change: &dyn Fn(&mut WorkerInfo)| {
        bench.board.index.beneath(|index| {
            let info = index.workers.get_mut(&worker);
            change(info.expect("it's there"));
        });
        bench.page.shows(&bench.board);
        let told = bench.told("absent").last().cloned();
        told.expect("it's told")["absent"].clone()
    };
    let gone = |info: &mut WorkerInfo| (info.online, info.gone_ms) = (false, Some(7_000));
    let absent = |why, since_ms| json!({"name": "linux-02", "why": why, "since_ms": since_ms});
    assert_eq!(is(&gone), absent("offline", Some(7_000)));
    assert_eq!(
        is(&|info| info.update.is_restarting = true),
        absent("updating", None)
    );
    let back = |info: &mut WorkerInfo| {
        (info.online, info.gone_ms, info.update.is_restarting) = (true, None, false);
    };
    assert_eq!(is(&back), Value::Null);
}

#[tokio::test]
async fn the_page_has_a_card_for_each_pull_request_also_after_a_rename() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![skips(1, 1)]);
    let at = |repository: &str, number| format!("https://github.com/{repository}/pull/{number}");
    let pr = |number, status: &str| -> PullRequest {
        let url = at("acme/api", number);
        let pr = json!({
            "number": number, "url": url, "state": "open", "checks": "none",
            "changes_requested": false, "status": status,
        });
        serde_json::from_value(pr).expect("a pull request")
    };
    let card = |repository: &str, number| -> PrCard {
        let url = at(repository, number);
        let card = json!({"number": number, "url": url, "title": "Its title", "state": "open"});
        serde_json::from_value(card).expect("a card")
    };
    bench.board.index.beneath(|index| {
        for (number, now_in) in [(1, "acme/api"), (2, "acme/backend")] {
            let id = PrId::new("acme/api", number).expect("an ID");
            index.prs.insert(id, card(now_in, number));
        }
    });
    let both = vec![pr(1, "conflicts"), pr(2, "ready")];
    bench.lists(thread, |summary| summary.has_pull_requests(both));
    let told = bench.told("made");
    let links = told[0]["made"].as_array().expect("cards").iter();
    let links: Vec<_> = links.map(|it| it["link"].clone()).collect();
    assert_eq!(links, [at("acme/api", 1), at("acme/backend", 2)]);
    let mut moved = pr(2, "ready");
    moved.url = at("acme/backend", 2);
    let both = vec![pr(1, "conflicts"), moved];
    bench.lists(thread, |summary| summary.has_pull_requests(both));
    let told = bench.told("made");
    assert_eq!(told[0]["made"][1]["link"], at("acme/backend", 2));
}

#[tokio::test(start_paused = true)]
async fn a_page_that_crashed_loads_again_and_shows_what_it_did() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![skips(1, 1)]);
    for _ in 0..2 * MAX_CRASHES {
        bench.page.crashed();
        assert_eq!(bench.reload_count(), 1);
        assert!(!bench.page.is_shown());
        bench.is_in(Around {
            pace: 2.,
            ..around()
        });
        assert_eq!(
            bench.told_all(),
            [] as [Value; 0],
            "nobody is there to hear"
        );
        bench.ready();
        let told = bench.told_all();
        assert_eq!(told[0]["tell"], "start");
        assert_eq!(told.last().expect("it hears more")["tell"], "load");
        assert!(bench.page.is_shown());
        tokio::time::advance(CRASH_WINDOW).await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_page_that_keeps_crashing_stays_away_until_another_thread_opens() {
    let mut threads = Threads::new();
    let [crashes, other] = ["a", "b"].map(|name| threads.thread(name, |_| {}));
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(crashes, vec![skips(1, 1)]);
    for _ in 1..MAX_CRASHES {
        bench.page.crashed();
        bench.ready();
    }
    assert_eq!(bench.reload_count(), MAX_CRASHES - 1);
    assert_ne!(bench.page.waiting(), Waiting::Crashed);
    bench.page.crashed();
    assert_eq!(bench.reload_count(), 0);
    assert_eq!(bench.page.waiting(), Waiting::Crashed);
    assert_eq!(bench.page.cant_show(), Some(KEEPS_CRASHING));
    tokio::time::advance(CRASH_WINDOW).await;
    assert_eq!(bench.page.waiting(), Waiting::Crashed);
    bench.page.open(&bench.board, crashes, None);
    assert_eq!(bench.reload_count(), 0, "it's open already");
    bench.page.open(&bench.board, other, None);
    assert_eq!(bench.reload_count(), 1);
    assert_eq!(bench.page.waiting(), Waiting::Loading);
    assert_eq!(bench.page.cant_show(), None);
    bench.ready();
    bench.shows(crashes, vec![skips(1, 1)]);
    assert_eq!(bench.reload_count(), 0, "the page is there");
}

#[tokio::test(start_paused = true)]
async fn what_a_page_asked_before_it_crashed_isnt_told_to_the_next() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![skips(1, 1)]);
    let answered = |bench: &Bench| {
        let page = bench.page.page_generation;
        What::AppAnswered(AppCall { page, id: 1 }, Ok(json!({"a": 1})))
    };
    let late = answered(&bench);
    bench.page.crashed();
    bench.ready();
    bench.comes(late);
    assert_eq!(bench.told("appReply"), [] as [Value; 0]);
    let its_own = answered(&bench);
    bench.comes(its_own);
    assert_eq!(bench.told("appReply").len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_page_made_again_after_it_kept_crashing_shows() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    bench.ready();
    bench.shows(thread, vec![skips(1, 1)]);
    for _ in 1..MAX_CRASHES {
        bench.page.crashed();
        bench.ready();
    }
    bench.page.crashed();
    assert_eq!(bench.page.waiting(), Waiting::Crashed);
    bench.ready();
    assert_ne!(bench.page.waiting(), Waiting::Crashed);
    assert_eq!(bench.page.cant_show(), None);
    assert!(bench.page.is_shown());
}

#[tokio::test]
async fn an_edit_thats_refused_goes_on_so_leaving_it_lets_the_message_go() {
    let mut bench = bench(Threads::new());
    let message = MessageId::made_at(1);
    let (begins, leaves) = (Said::BeginEdit { message }, Said::LeaveEdit { message });
    let text = "/goal clear".to_owned();
    let saves = Said::EditMessage { message, text };
    let edit = bench.page.edit_of(&begins);
    assert_eq!(bench.page.edit_of(&saves), edit);
    bench.comes(What::Settled(saves.about(), Ended::Refused, edit));
    assert_eq!(bench.page.edit_of(&begins), edit);
    assert_eq!(bench.page.edit_of(&leaves), edit);
    bench.comes(What::Settled(saves.about(), Ended::Done, edit));
    assert_ne!(bench.page.edit_of(&begins), edit);
}

#[tokio::test]
async fn linked_files_and_galleries_open_through_the_shared_viewer() {
    let mut threads = Threads::new();
    let thread = threads.thread("a", |_| {});
    let mut bench = bench(threads);
    bench.ready();
    let link = bench.board.link.clone().unwrap();
    bench.page.open_file(
        &link,
        thread,
        "/tmp/pawn.glb".into(),
        "model/gltf-binary".into(),
        44_000,
    );
    let only = bench.told("only");
    assert_eq!(only.len(), 1);
    assert_eq!(only[0]["path"], "/tmp/pawn.glb");
    assert_eq!(only[0]["block"]["mime"], "model/gltf-binary");
    let blob_id = only[0]["block"]["data"]["blob"]["id"].as_str().unwrap();
    let preview = format!("/preview/{thread}/{blob_id}");
    let (tx, rx) = tokio::sync::oneshot::channel();
    bench.page.serves().media(&preview, move |found| {
        let _ = tx.send(found);
    });
    assert_eq!(rx.await.unwrap(), Err(NotShown::NoPreview));

    let items = vec![
        GalleryItem::File {
            path: "/tmp/a.jpg".into(),
            mime: Some("image/jpeg".into()),
            bytes: Some(100),
        },
        GalleryItem::File {
            path: "/tmp/b.jpg".into(),
            mime: Some("image/jpeg".into()),
            bytes: Some(200),
        },
    ];
    bench.page.open_gallery(&link, thread, items, 1, vec![]);
    let galleries = bench.told("gallery");
    assert_eq!(galleries.len(), 1);
    assert_eq!(galleries[0]["at"], 1);
    assert_eq!(galleries[0]["pictures"].as_array().unwrap().len(), 2);
    bench.page.show_at(0);
    let shown_at = bench.told("showAt");
    assert_eq!(shown_at.last().unwrap()["at"], 0);

    let event = Event {
        seq: 42,
        at_ms: 42_000,
        kind: EventKind::Shown {
            by: "show".into(),
            content: vec![Block::Image {
                mime: "image/png".into(),
                data: Data::Base64("aGk=".into()),
                name: Some("shot.png".into()),
                looks: Looks::default(),
            }],
            title: None,
        },
    };
    let at = BlockRef { seq: 42, index: 0 };
    bench.page.open_gallery(
        &link,
        thread,
        vec![GalleryItem::Block { at }],
        0,
        vec![event],
    );
    assert!(bench.page.copies_block(at).is_some());
    assert!(bench.page.saves_block(at).is_some());
}

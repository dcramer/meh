use super::*;
use meh_harness::fuzz_helpers::{self as odd, Heard};
use meh_proto::profile::Account;
use serde_json::from_value;
use std::collections::BTreeSet;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::io::{BufReader, DuplexStream, Lines, ReadHalf, WriteHalf, duplex, split};

struct Adapter {
    asked: Lines<BufReader<ReadHalf<DuplexStream>>>,
    says: WriteHalf<DuplexStream>,
}

impl Adapter {
    async fn is_asked(&mut self) -> Value {
        let line = self.asked.next_line().await.unwrap().unwrap();
        serde_json::from_str(&line).unwrap()
    }

    async fn says(&mut self, what: Value) {
        let line = format!("{what}\n");
        self.says.write_all(line.as_bytes()).await.unwrap();
    }

    async fn answers(&mut self, asked: &Value, result: Value) {
        let id = &asked["id"];
        self.says(json!({"jsonrpc": "2.0", "id": id, "result": result}))
            .await;
    }

    async fn refuses(&mut self, asked: &Value, code: i64, why: &str) {
        let error = json!({"code": code, "message": why});
        let id = &asked["id"];
        self.says(json!({"jsonrpc": "2.0", "id": id, "error": error}))
            .await;
    }
}

fn start() -> wire::Start {
    from_value(json!({
        "protocol": wire::KEYS_ONLY,
        "program": "/agents/pi",
        "folder": "/work",
        "keeps_in": "/accounts/pi",
        "choice": {"model": "acme/one"},
    }))
    .unwrap()
}

type Began = (Session, mpsc::UnboundedReceiver<Output>);

fn paid(by: Option<SignInSpec>) -> Paid {
    let adapter = json!({"name": "Pi", "command": "", "args": [], "keeps_in": "", "protocol": 2});
    let adapter = from_value(adapter).unwrap();
    Paid { by, adapter }
}

async fn begins(answer: Result<Value, i64>) -> (Result<Began, NoStart>, Adapter) {
    begins_with(paid(None), answer).await
}

async fn begins_with(paid: Paid, answer: Result<Value, i64>) -> (Result<Began, NoStart>, Adapter) {
    let (ours, theirs) = duplex(1 << 20);
    let (reader, writer) = split(ours);
    let (asked, says) = split(theirs);
    let asked = BufReader::new(asked).lines();
    let mut adapter = Adapter { asked, says };
    let its = async {
        let first = adapter.is_asked().await;
        assert_eq!(first["method"], "start");
        match answer {
            Ok(answer) => adapter.answers(&first, answer).await,
            Err(code) => adapter.refuses(&first, code, "no").await,
        }
        adapter
    };
    let start = start();
    let may_go_on: MayGoOn = Box::new(|| Box::pin(async {}));
    tokio::join!(Session::start(paid, reader, writer, &start, may_go_on), its)
}

async fn a_session() -> (Session, mpsc::UnboundedReceiver<Output>, Adapter) {
    let can = json!({"steer": true, "names_threads": true});
    a_session_that(json!({"session": "s1", "can": can})).await
}

async fn a_session_that(is: Value) -> (Session, mpsc::UnboundedReceiver<Output>, Adapter) {
    let (started, adapter) = begins(Ok(is)).await;
    let (session, outputs) = started.map_err(|why| format!("{why:?}")).unwrap();
    (session, outputs, adapter)
}

#[tokio::test]
async fn a_session_only_goes_on_if_its_profile_pays() {
    let dana = Account::Subscription {
        email: Some("dana@acme.dev".to_owned()),
        plan: None,
        organization: None,
    };
    let starts = async |answer: Value| {
        let sign_in = SignInSpec {
            who: Some(dana.clone()),
            ..SignInSpec::default()
        };
        begins_with(paid(Some(sign_in)), Ok(answer)).await.0
    };
    let by = |email: &str| json!({"session": "s1", "who": {"signed_in": {"email": email}}});
    assert!(starts(by("Dana@acme.dev")).await.is_ok());
    let sam = starts(by("sam@acme.dev")).await;
    assert!(matches!(sam, Err(NoStart::NotSignedIn)));
    let nobody = starts(json!({"session": "s1"})).await;
    assert!(matches!(nobody, Err(NoStart::NotSignedIn)));
    let nameless = starts(json!({"session": "s1", "who": {"signed_in": {}}})).await;
    assert!(matches!(nameless, Err(NoStart::Because(_))));
}

#[test]
fn only_an_agent_that_signs_in_itself_says_what_limits_it_has() {
    let said = json!({"method": "limits", "params": {"limits": [
        {"window": "week", "used_percent": 12}]}});
    let said: Said = from_value(said).unwrap();
    let hears = |has_limits| {
        State::of("s1".to_owned(), Can::default(), has_limits)
            .hears(said.clone())
            .unwrap()
    };
    assert!(matches!(&hears(true)[..], [Output::Quota(all)] if all[0].used_percent == 12.0));
    assert_eq!(hears(false), []);
}

#[test]
fn only_a_tool_that_doesnt_show_itself_is_a_step() {
    let called = |tool: &str, subject: &str| {
        let step = json!({"id": "t1", "kind": "other", "subject": subject, "status": "running",
            "tool": tool});
        let said: Said = from_value(json!({"method": "step", "params": step})).unwrap();
        let mut state = State::of("s1".to_owned(), Can::default(), false);
        state.turn = Some(TurnUsage::default());
        let subjects = state.hears(said).unwrap().into_iter().map(|out| match out {
            Output::Event(EventKind::Step(step)) => step.subject,
            other => panic!("{other:?}"),
        });
        subjects.collect::<Vec<_>>()
    };
    let none: [&str; 0] = [];
    assert_eq!(called("meh.user_ask", "meh.user_ask"), none);
    for (tool, subject) in [
        ("meh.skill_load", "skill_load"),
        ("meh_connectors.linear_find", "linear_find"),
        ("acme.ship", "acme.ship"),
    ] {
        assert_eq!(called(tool, tool), [subject]);
    }
    assert_eq!(called("acme.ship", "the site"), ["the site"]);
}

#[tokio::test]
async fn why_it_didnt_start_is_told_apart() {
    for (code, why) in [
        (wire::NOT_SIGNED_IN, NoStart::NotSignedIn),
        (wire::SESSION_GONE, NoStart::SessionGone),
        (-1, NoStart::Because("no".to_owned())),
    ] {
        let (started, _adapter) = begins(Err(code)).await;
        assert_eq!(started.err(), Some(why));
    }
    let (started, _adapter) = begins(Ok(json!({"no": "session"}))).await;
    assert!(matches!(started.err(), Some(NoStart::Because(_))));
}

#[tokio::test]
async fn a_message_is_heard_or_dropped_once_and_only_if_it_was_given() {
    let (session, mut outputs, mut adapter) = a_session().await;
    let asked = json!({});
    let (sent, ()) = tokio::join!(session.hand_over(wire::SAY, "h1", asked), async {
        let said = adapter.is_asked().await;
        adapter.answers(&said, json!({})).await;
    });
    sent.unwrap();
    for (said, _) in [heard("another"), heard("h1"), heard("h1")] {
        adapter.says(said).await;
    }
    let dropped = json!({"method": "dropped", "params": {"message": "h1"}});
    adapter.says(dropped).await;
    adapter.says(json!({"method": "signed_out"})).await;
    assert_eq!(outputs.recv().await, Some(heard("h1").1));
    assert_eq!(outputs.recv().await, Some(Output::SignedOut));
}

#[tokio::test]
async fn a_refusal_is_certain_and_silence_isnt() {
    for code in [wire::NEVER, wire::STOPPED, wire::UNSURE, -1] {
        let (session, _outputs, mut adapter) = a_session().await;
        let (sent, ()) = tokio::join!(session.hand_over(wire::SAY, "h1", json!({})), async {
            let said = adapter.is_asked().await;
            adapter.refuses(&said, code, "no").await;
        });
        let expected = match code {
            wire::NEVER => NotSent::Never("no".to_owned()),
            wire::STOPPED => NotSent::Stopped,
            wire::UNSURE => NotSent::Unsure,
            _ => NotSent::Refused("no".to_owned()),
        };
        let is_in_doubt = expected == NotSent::Unsure;
        assert_eq!(sent, Err(expected));
        let state = session.state.lock().unwrap();
        assert_eq!(state.unheard.is_empty(), !is_in_doubt);
    }
    let (session, _outputs, mut adapter) = a_session().await;
    let (sent, ()) = tokio::join!(session.hand_over(wire::SAY, "h1", json!({})), async move {
        adapter.is_asked().await;
    });
    assert_eq!(sent, Err(NotSent::Unsure));
}

#[tokio::test]
async fn an_adapter_that_dies_in_a_turn_cuts_it_off() {
    let (_session, mut outputs, mut adapter) = a_session().await;
    adapter.says(json!({"method": "turn_began"})).await;
    drop(adapter);
    let began = Output::Event(EventKind::TurnStarted);
    assert_eq!(outputs.recv().await, Some(began));
    let cut_off = Output::CutOff("Pi stopped unexpectedly".to_owned());
    assert_eq!(outputs.recv().await, Some(cut_off));
    assert_eq!(outputs.recv().await, None);
}

fn usual() -> Vec<Value> {
    let step = |status: &str| json!({"id": "t1", "kind": "run", "subject": "ls", "status": status});
    let usage = json!({"input": 9, "output": 2, "cache_read": 1, "cache_write": 0});
    let used =
        json!({"model": "acme/one", "usage": usage, "began_ms": 1, "ended_ms": 2, "helper": "h"});
    let ended = |how: &str| json!({"method": "turn_ended", "params": {"how": how}});
    let one = |method: &str, params: Value| json!({"method": method, "params": params});
    vec![
        json!({"method": "turn_began"}),
        ended("finished"),
        ended("stopped"),
        one("turn_ended", json!({"how": "failed", "error": "no"})),
        one("heard", json!({"message": "h1", "saved": true})),
        one("dropped", json!({"message": "h2"})),
        one("writes", json!({"reply": "r1", "append": "a"})),
        one("wrote", json!({"reply": "r1", "text": "ab"})),
        json!({"method": "thinks"}),
        one("step", step("running")),
        one("step", step("done")),
        one("step", step("failed")),
        one("plan", json!({"items": []})),
        json!({"method": "compacted"}),
        one("used", used),
        one(
            "blocked",
            json!({"category": "cyber", "went_on_with": "acme/two"}),
        ),
        one(
            "asks",
            json!({"question": "q1", "text": "Which?", "choices": ["a"]}),
        ),
        one("named", json!({"title": "A name"})),
        one("can", json!({"steer": false})),
        one("rests", json!({"can": true, "may_begin": false})),
        one("cut_off", json!({"error": "It lost its place"})),
        one(
            "turn_ended",
            json!({"how": "finished", "used": {"input": 9, "output": 2, "cache_read": 0,
            "cache_write": 0, "by_model": {"acme/one": usage}}}),
        ),
        one(
            "wrote",
            json!({"reply": "r1", "content": [{"type": "text", "text": "ab"}]}),
        ),
        one(
            "paused",
            json!({"window": "5-hour", "until_ms": 9, "auto_resume": true}),
        ),
        one(
            "background",
            json!({"tasks": [{"id": "b1", "subject": "npm test"}]}),
        ),
        one(
            "background_said",
            json!({"task": "b1", "command": "npm test", "output": "ok"}),
        ),
        one(
            "workflow",
            json!({"task": "b1", "steps": [{"name": "Fix", "agents":
                [{"id": "a1", "name": "phones", "status": "running"}]}]}),
        ),
        one("wake_ups", json!({"wake_ups": [{"id": "w1", "at_ms": 9}]})),
        one("plans_nothing", json!({"is_so": true})),
        one("session", json!({"session": "s2"})),
        one(
            "limits",
            json!({"limits": [{"window": "week", "used_percent": 12}]}),
        ),
    ]
}

#[test]
fn whatever_an_adapter_says_a_turn_stays_whole() {
    for seed in odd::SEEDS {
        let mut dice = odd::dice(seed);
        let can = Can {
            names_threads: true,
            runs_in_the_background: true,
            ..Can::default()
        };
        let mut state = State::of("s1".to_owned(), can, seed % 2 == 0);
        state.unheard = ["h1", "h2"].map(str::to_owned).to_vec();
        let mut heard = Heard::default();
        let said = odd::conversation(&usual(), &mut dice);
        let mut finished = BTreeSet::new();
        for mut said in said {
            let method = said["method"].as_str().unwrap_or_default().to_owned();
            let ends = ["turn_ended", "cut_off"].contains(&method.as_str());
            let params = said.get_mut("params").map(Value::take);
            for output in state.reads("Pi", &method, params.unwrap_or_default()) {
                if let Output::Event(EventKind::Step(step)) = &output {
                    assert!(!finished.contains(&step.id), "seed {seed}: {step:?}");
                    if step.status != StepStatus::Running {
                        finished.insert(step.id.clone());
                    }
                }
                if let Output::Event(EventKind::Asked { blocks: true, .. }) = &output {
                    assert_eq!(heard.question, None, "seed {seed}");
                }
                heard.hears(output);
            }
            assert!(!(ends && heard.in_turn), "seed {seed}");
            if let Some(question) = heard.question.filter(|_| seed % 3 != 0) {
                heard.question = None;
                state.questions.remove(&question).unwrap();
                state
                    .asks_the_next(question)
                    .into_iter()
                    .for_each(|it| heard.hears(it));
            }
        }
        assert_eq!(heard.in_turn, state.turn.is_some());
        let once = |all: &[String], one: &str| all.iter().filter(|it| *it == one).count();
        for one in ["h1", "h2"] {
            assert!(once(&heard.heard, one) + once(&heard.dropped, one) <= 1);
        }
        for output in state.is_gone("Pi stopped".to_owned()) {
            heard.hears(output);
        }
        assert!(!heard.in_turn);
    }
}

#[tokio::test]
async fn each_turn_is_paid_by_the_profile_or_isnt_given() {
    let sign_in = SignInSpec {
        who: Some(Account::Subscription {
            email: Some("dana@acme.dev".to_owned()),
            plan: None,
            organization: None,
        }),
        ..SignInSpec::default()
    };
    let by = |email: &str| json!({"who": {"signed_in": {"email": email}}});
    let mut answer = by("dana@acme.dev");
    answer["session"] = json!("s1");
    let (started, mut adapter) = begins_with(paid(Some(sign_in)), Ok(answer)).await;
    let (session, _outputs) = started.map_err(|why| format!("{why:?}")).unwrap();
    for (who, then) in [
        (by("dana@acme.dev"), Ok(())),
        (by("sam@client.co"), Err(NotSent::NotSignedIn)),
        (json!({"who": null}), Err(NotSent::NotSignedIn)),
    ] {
        let its = async {
            let asked = adapter.is_asked().await;
            assert_eq!(asked["method"], "who");
            adapter.answers(&asked, who).await;
        };
        let (is_paid, ()) = tokio::join!(session.is_still_paid_by_its_profile(), its);
        assert_eq!(is_paid, then);
    }
}

fn agent(session: Session) -> Adapted {
    Adapted {
        session,
        ends: Box::new(|| Box::pin(async { Ok(()) })),
        _door: None,
    }
}

async fn asks_something(
    adapter: &mut Adapter,
    outputs: &mut mpsc::UnboundedReceiver<Output>,
) -> QuestionId {
    let asked = json!({"question": "q1", "text": "Which?", "choices": ["a", "b"], "pick": 1});
    for said in [
        json!({"method": "turn_began"}),
        json!({"method": "asks", "params": asked}),
    ] {
        adapter.says(said).await;
    }
    assert_eq!(
        outputs.recv().await,
        Some(Output::Event(EventKind::TurnStarted))
    );
    match outputs.recv().await {
        Some(Output::Event(EventKind::Asked {
            id, pick: Some(1), ..
        })) => id,
        other => panic!("{other:?}"),
    }
}

fn heard(message: &str) -> (Value, Output) {
    let params = json!({"message": message, "saved": true});
    let read = Output::Heard {
        handover: message.to_owned(),
        is_saved: true,
    };
    (json!({"method": "heard", "params": params}), read)
}

#[tokio::test]
async fn an_answer_is_handed_over_once_and_heard_unless_it_was_refused() {
    for (code, expected) in [
        (None, Ok(())),
        (Some(wire::UNSURE), Err(NotSent::Unsure)),
        (Some(-1), Err(NotSent::Refused("not now".into()))),
    ] {
        let (session, mut outputs, mut adapter) = a_session().await;
        let question = asks_something(&mut adapter, &mut outputs).await;
        let agent = agent(session);
        let its = async {
            let asked = adapter.is_asked().await;
            let expected =
                json!({"message": question.to_string(), "question": "q1", "answer": "b"});
            assert_eq!(
                (&asked["method"], &asked["params"]),
                (&json!("answer"), &expected)
            );
            match code {
                Some(code) => adapter.refuses(&asked, code, "not now").await,
                None => adapter.answers(&asked, json!({})).await,
            }
        };
        let (answered, ()) = tokio::join!(agent.answer(question, "b"), its);
        assert_eq!(answered, expected);
        let again = agent.answer(question, "a").await;
        assert!(matches!(again, Err(NotSent::Refused(_))));
        let (says, read) = heard(&question.to_string());
        adapter.says(says.clone()).await;
        adapter.says(says).await;
        if !matches!(expected, Err(NotSent::Refused(_))) {
            assert_eq!(outputs.recv().await, Some(read));
        }
        odd::all_is_quiet().await;
        assert!(outputs.try_recv().is_err(), "{code:?}");
    }
}

#[tokio::test]
async fn a_message_it_may_have_got_is_still_heard() {
    let (session, mut outputs, mut adapter) = a_session().await;
    let agent = agent(session);
    let unsure = async {
        let asked = adapter.is_asked().await;
        adapter.refuses(&asked, wire::UNSURE, "no idea").await;
    };
    let (sent, ()) = tokio::join!(agent.steer("h1", &[]), unsure);
    assert_eq!(sent, Err(NotSent::Unsure));
    let (says, read) = heard("h1");
    adapter.says(says).await;
    assert_eq!(outputs.recv().await, Some(read));
}

#[tokio::test]
async fn it_is_only_asked_for_what_it_said_it_can() {
    let (session, _outputs, _adapter) = a_session().await;
    let plain = agent(session);
    assert_eq!(plain.move_to_background().await, Ok(false));
    let can = json!({"moves_to_background": true});
    let is = json!({"session": "s1", "can": can});
    let (session, _outputs, mut adapter) = a_session_that(is).await;
    let able = agent(session);
    let its = async {
        let asked = adapter.is_asked().await;
        assert_eq!(asked["method"], "move_to_background");
        adapter.answers(&asked, json!({"has_moved": true})).await;
    };
    let (moved, ()) = tokio::join!(able.move_to_background(), its);
    assert_eq!(moved, Ok(true));
}

#[test]
fn its_own_count_of_a_turn_goes_before_what_was_added_up() {
    let usage =
        |input: u64| json!({"input": input, "output": 0, "cache_read": 0, "cache_write": 0});
    let used = json!({"model": "acme/one", "usage": usage(3), "began_ms": 1, "ended_ms": 2});
    let ends = |more: Value| {
        let mut state = State::of("s1".to_owned(), Can::default(), false);
        let mut said = json!({"how": "finished"});
        said.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let all = [
            json!({"method": "turn_began"}),
            json!({"method": "used", "params": used}),
            json!({"method": "turn_ended", "params": said}),
        ];
        let outputs = all.map(|said| state.hears(from_value(said).unwrap()).unwrap());
        match &outputs[2][..] {
            [Output::Event(EventKind::TurnFinished { usage, .. })] => usage.all.input,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(ends(json!({})), 3);
    assert_eq!(ends(json!({"used": usage(7)})), 7);
}

#[test]
fn used_outside_a_turn_does_not_leak_into_the_next_and_a_duplicate_begin_keeps_observations() {
    let usage = |input: u64| {
        let used = json!({"model": "acme/one", "usage": {"input": input, "output": 0,
            "cache_read": 0, "cache_write": 0}, "began_ms": 1, "ended_ms": 2});
        from_value::<Said>(json!({"method": "used", "params": used})).unwrap()
    };
    let mut state = State::of("s1".to_owned(), Can::default(), false);
    assert_eq!(state.hears(usage(11)), Ok(vec![]));
    assert_eq!(
        state.hears(Said::TurnBegan),
        Ok(vec![Output::Event(EventKind::TurnStarted)])
    );
    assert_eq!(state.hears(usage(3)).unwrap().len(), 1);
    assert_eq!(state.hears(Said::TurnBegan), Ok(vec![]));
    assert_eq!(state.hears(usage(4)).unwrap().len(), 1);
    let ended =
        from_value::<Said>(json!({"method": "turn_ended", "params": {"how": "finished"}})).unwrap();
    let outputs = state.hears(ended).unwrap();
    match &outputs[..] {
        [Output::Event(EventKind::TurnFinished { usage, .. })] => {
            assert_eq!(usage.all.input, 7);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(state.hears(usage(9)), Ok(vec![]));
}

#[test]
fn a_new_session_is_the_one_it_goes_on_with() {
    let mut state = State::of("s1".to_owned(), Can::default(), false);
    let session = |to: &str| Said::Session {
        session: to.to_owned(),
    };
    assert_eq!(
        state.hears(session("s2")),
        Ok(vec![Output::Session("s2".to_owned())])
    );
    assert_eq!(state.hears(session("s2")), Ok(vec![]));
    assert!(state.hears(session("")).is_err());
    assert_eq!(state.session, "s2");
}

#[test]
fn only_a_plan_can_be_used_up() {
    let paused = || {
        let its = json!({"window": "week", "until_ms": 9, "auto_resume": true});
        from_value(json!({"method": "paused", "params": its})).unwrap()
    };
    let hears = |has_limits| {
        let mut state = State::of("s1".to_owned(), Can::default(), has_limits);
        state.hears(Said::TurnBegan).unwrap();
        state.hears(paused()).unwrap().len()
    };
    assert_eq!((hears(true), hears(false)), (1, 0));
}

fn reads(state: &mut State, method: &str, params: Value) -> Vec<Output> {
    state.reads("Pi", method, params)
}

#[test]
fn a_turn_whose_end_or_question_cant_be_read_is_over() {
    let after = |method: &str, params: Value| {
        let mut state = State::of("s1".to_owned(), Can::default(), false);
        reads(&mut state, "turn_began", Value::Null);
        let outputs = reads(&mut state, method, params);
        (outputs, state.turn.is_some())
    };
    let (outputs, in_turn) = after("turn_ended", json!({"how": "tired"}));
    let [Output::Event(EventKind::TurnFinished { end, .. })] = &outputs[..] else {
        panic!("{outputs:?}");
    };
    assert!(matches!(end, TurnEnd::Failed { error } if error.starts_with("Pi's adapter")));
    assert!(!in_turn);
    for (method, params) in [
        ("cut_off", Value::Null),
        ("asks", json!({"question": "q1"})),
        (
            "asks",
            json!({"question": "q1", "text": "Which?", "pick": 3}),
        ),
    ] {
        let (outputs, in_turn) = after(method, params);
        assert!(matches!(&outputs[..], [Output::CutOff(why)] if why.starts_with("Pi's adapter")));
        assert!(!in_turn, "{method}");
    }
    for (method, params) in [
        ("step", json!({"id": 3})),
        ("asks", json!({"question": "q1", "blocks": false})),
    ] {
        assert_eq!(after(method, params), (vec![], true), "{method}");
    }
}

#[tokio::test]
async fn a_second_question_waits_until_the_first_is_answered() {
    let (session, mut outputs, mut adapter) = a_session().await;
    adapter.says(json!({"method": "turn_began"})).await;
    for question in ["q1", "q2"] {
        let asks = json!({"question": question, "text": question});
        adapter
            .says(json!({"method": "asks", "params": asks}))
            .await;
    }
    adapter.says(json!({"method": "thinks"})).await;
    adapter
        .says(json!({"method": "thinking", "params": {"summary": "Checking the tests"}}))
        .await;
    outputs.recv().await.unwrap();
    let asked = |output: Option<Output>| match output {
        Some(Output::Event(EventKind::Asked { id, question, .. })) => (id, question),
        other => panic!("{other:?}"),
    };
    let (first, text) = asked(outputs.recv().await);
    assert_eq!(text, "q1");
    assert_eq!(
        outputs.recv().await,
        Some(Output::Live(Live::Thinking { summary: None }))
    );
    assert_eq!(
        outputs.recv().await,
        Some(Output::Live(Live::Thinking {
            summary: Some("Checking the tests".into()),
        }))
    );
    let agent = agent(session);
    for (id, question) in [(first, "q1"), (QuestionId::made_at(0), "q2")] {
        let id = match question {
            "q2" => asked(outputs.recv().await).0,
            _ => id,
        };
        let answered = agent.answer(id, "Yes");
        let (taken, ()) = tokio::join!(answered, async {
            let request = adapter.is_asked().await;
            assert_eq!(request["params"]["question"], question);
            adapter.answers(&request, json!({})).await;
        });
        assert_eq!(taken, Ok(()));
    }
}

#[test]
fn a_step_never_changes_one_from_an_earlier_turn() {
    let mut state = State::of("s1".to_owned(), Can::default(), false);
    let mut turn = |helper: &str| {
        reads(&mut state, "turn_began", Value::Null);
        let step = |id: &str, helper: Option<&str>| json!({"id": id, "kind": "run", "subject": "ls", "status": "running", "helper": helper});
        let mut ids = vec![];
        for said in [step("t1", None), step("t2", Some(helper))] {
            for output in reads(&mut state, "step", said) {
                if let Output::Event(EventKind::Step(step)) = output {
                    ids.push((step.id, step.helper));
                }
            }
        }
        reads(&mut state, "turn_ended", json!({"how": "finished"}));
        ids
    };
    let (first, second) = (turn("t1"), turn("t1"));
    assert_ne!(first[0].0, second[0].0);
    for turn in [&first, &second] {
        assert_eq!(turn[1].1.as_ref(), Some(&turn[0].0));
    }
    assert_eq!(turn("somebody")[1].1.as_deref(), Some("somebody"));
}

#[test]
fn a_step_that_ends_twice_is_only_there_once() {
    let mut state = State::of("s1".to_owned(), Can::default(), false);
    let ends = json!({"id": "t1", "kind": "run", "subject": "ls", "status": "done"});
    for _ in 0..2 {
        reads(&mut state, "turn_began", Value::Null);
        assert_eq!(reads(&mut state, "step", ends.clone()).len(), 2);
        assert_eq!(reads(&mut state, "step", ends.clone()), []);
        reads(&mut state, "turn_ended", json!({"how": "finished"}));
    }
}

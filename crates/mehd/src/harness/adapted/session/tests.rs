use super::*;
use meh_harness::odd::{self, Heard};
use serde_json::from_value;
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
        "protocol": wire::VERSION,
        "program": "/agents/pi",
        "folder": "/work",
        "keeps_in": "/accounts/pi",
        "choice": {"model": "acme/one"},
    }))
    .unwrap()
}

type Began = (Session, mpsc::UnboundedReceiver<Output>);

async fn begins(answer: Result<Value, i64>) -> (Result<Began, NoStart>, Adapter) {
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
    let (started, adapter) =
        tokio::join!(Session::start("Pi", reader, writer, &start, may_go_on), its);
    (started, adapter)
}

async fn a_session() -> (Session, mpsc::UnboundedReceiver<Output>, Adapter) {
    let can = json!({"steer": true, "names_threads": true});
    let (started, adapter) = begins(Ok(json!({"session": "s1", "can": can}))).await;
    let (session, outputs) = started.map_err(|why| format!("{why:?}")).unwrap();
    (session, outputs, adapter)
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
    let heard =
        |message: &str| json!({"method": "heard", "params": {"message": message, "saved": true}});
    for said in [heard("another"), heard("h1"), heard("h1")] {
        adapter.says(said).await;
    }
    let dropped = json!({"method": "dropped", "params": {"message": "h1"}});
    adapter.says(dropped).await;
    adapter.says(json!({"method": "signed_out"})).await;
    let only = Output::Heard {
        handover: "h1".to_owned(),
        is_saved: true,
    };
    assert_eq!(outputs.recv().await, Some(only));
    assert_eq!(outputs.recv().await, Some(Output::SignedOut));
}

#[tokio::test]
async fn a_refusal_is_certain_and_silence_isnt() {
    for code in [wire::NEVER, -1] {
        let (session, _outputs, mut adapter) = a_session().await;
        let (sent, ()) = tokio::join!(session.hand_over(wire::SAY, "h1", json!({})), async {
            let said = adapter.is_asked().await;
            adapter.refuses(&said, code, "no").await;
        });
        let expected = match code {
            wire::NEVER => NotSent::Never("no".to_owned()),
            _ => NotSent::Refused("no".to_owned()),
        };
        assert_eq!(sent, Err(expected));
        assert!(session.state.lock().unwrap().unheard.is_empty());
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
    let used = json!({"model": "acme/one", "usage": usage, "began_ms": 1, "ended_ms": 2});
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
        one("withdraws", json!({"question": "q1"})),
        one("named", json!({"title": "A name"})),
        one("can", json!({"steer": false})),
        one("rests", json!({"can": true, "may_begin": false})),
    ]
}

#[test]
fn whatever_an_adapter_says_a_turn_stays_whole() {
    for seed in odd::SEEDS {
        let mut dice = odd::dice(seed);
        let can = Can {
            names_threads: true,
            ..Can::default()
        };
        let mut state = State::of(can);
        state.unheard = ["h1", "h2"].map(str::to_owned).to_vec();
        let mut heard = Heard::default();
        let said = odd::conversation(&usual(), &mut dice);
        for said in said {
            if let Ok(said) = from_value::<Said>(said) {
                for output in state.hears(said) {
                    heard.hears(output);
                }
            }
        }
        assert_eq!(heard.in_turn, state.in_turn);
        let once = |all: &[String], one: &str| all.iter().filter(|it| *it == one).count();
        for one in ["h1", "h2"] {
            assert!(once(&heard.heard, one) + once(&heard.dropped, one) <= 1);
        }
        for output in state.is_gone("Pi") {
            heard.hears(output);
        }
        assert!(!heard.in_turn);
    }
}

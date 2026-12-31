use meh_claude::session::Sidecar;
use meh_harness::{
    GivenBack, Host, LiveAgent, LiveStart, NotSent, Output, StartSession, Work,
    fuzz_helpers::all_is_quiet,
};
use meh_proto::{
    content::Block,
    event::{BackgroundTask, EventKind, Live, ModelChoice, StepKind, TurnEnd},
    id::ThreadId,
    profile::Harness,
};
use meh_testing::TestDir;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path, sync::Arc};
use tokio::{
    io::{
        AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines, ReadHalf, WriteHalf, duplex,
    },
    sync::{Notify, mpsc},
};

const SESSION: &str = "11111111-2222-4333-8444-555555555555";

struct Node {
    heard: Lines<BufReader<ReadHalf<DuplexStream>>>,
    says: WriteHalf<DuplexStream>,
}

impl Node {
    async fn hears(&mut self, method: &str) -> Value {
        let line = self.heard.next_line().await.unwrap().unwrap();
        let message: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(message["method"], method, "{message}");
        message
    }

    async fn write(&mut self, message: Value) {
        let line = format!("{message}\n");
        self.says.write_all(line.as_bytes()).await.unwrap();
    }

    async fn takes(&mut self, method: &str, result: Value) -> Value {
        let mut asked = self.hears(method).await;
        self.write(json!({"id": asked["id"], "result": result}))
            .await;
        asked["params"].take()
    }

    async fn says(&mut self, message: Value) {
        self.notes("message", json!({"run": 0, "message": message}))
            .await;
    }

    async fn notes(&mut self, method: &str, params: Value) {
        self.write(json!({"method": method, "params": params}))
            .await;
    }

    async fn reads(&mut self, handover: &str) {
        self.says(json!({"type": "user", "uuid": handover, "isReplay": true}))
            .await;
    }

    async fn ends_its_turn(&mut self) {
        self.says(json!({"type": "result", "subtype": "success"}))
            .await;
    }
}

#[derive(Default)]
struct Pauses {
    asked: Notify,
    may_go_on: Arc<Notify>,
}

impl Host for Pauses {
    fn call(&self, _: ThreadId, _: String, _: Value) -> Work<Value> {
        Box::pin(async { json!({"content": []}) })
    }

    fn finished_a_step(&self, _: ThreadId) -> Work<()> {
        self.asked.notify_one();
        let may_go_on = self.may_go_on.clone();
        Box::pin(async move { may_go_on.notified().await })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum By {
    Today,
    Acp,
}

struct Session {
    agent: Box<dyn LiveAgent>,
    outputs: mpsc::UnboundedReceiver<Output>,
    node: Node,
    host: Arc<Pauses>,
}

async fn starts(by: By, resume: Option<&str>) -> Session {
    let (ours, theirs) = duplex(1 << 22);
    let (reader, writer) = tokio::io::split(ours);
    let (heard, says) = tokio::io::split(theirs);
    let heard = BufReader::new(heard).lines();
    let mut node = Node { heard, says };
    let host = Arc::new(Pauses::default());
    let sidecar = Arc::new(Sidecar::connect(reader, writer, Some(host.clone())));
    let spec = StartSession {
        choice: choice("sonnet"),
        tools: json!([]),
        resume: resume.map(str::to_owned),
        ..StartSession::pretend(ThreadId::made_at(1), Harness::ClaudeCode, "/work".into())
    };
    let environment = BTreeMap::new();
    let start = async {
        match by {
            By::Today => {
                let started = sidecar.start(spec, &environment, Path::new("meh")).await;
                let Ok((agent, outputs)) = started else {
                    panic!("it didn't start")
                };
                let agent: Box<dyn LiveAgent> = Box::new(agent);
                (agent, outputs)
            }
            By::Acp => {
                let sidecar = sidecar.clone();
                let started = meh_claude_acp::start(sidecar, spec, &environment, Path::new("meh"));
                let Ok(LiveStart::Started { agent, outputs }) = started.await else {
                    panic!("it didn't start")
                };
                (agent, outputs)
            }
        }
    };
    let ((agent, outputs), _) = tokio::join!(start, node.takes("start", json!({})));
    std::mem::forget(sidecar);
    Session {
        agent,
        outputs,
        node,
        host,
    }
}

fn choice(model: &str) -> ModelChoice {
    ModelChoice {
        model: model.into(),
        effort: None,
    }
}

fn text(text: &str) -> [Block; 1] {
    [Block::text(text)]
}

fn heard(handover: &str) -> Output {
    Output::Heard {
        handover: handover.to_owned(),
        is_saved: false,
    }
}

const BEGAN: Output = Output::Event(EventKind::TurnStarted);

impl Session {
    async fn sends(&mut self, handover: &str) -> Value {
        let (content, choice) = (text("Build it."), choice("sonnet"));
        let sent = self.agent.send(handover, &content, &choice);
        let (sent, params) = tokio::join!(sent, self.node.takes("send", json!({})));
        sent.unwrap();
        params
    }

    async fn steers(&mut self, handover: &str) -> Value {
        let content = text("And test it.");
        let steered = self.agent.steer(handover, &content);
        let (steered, params) = tokio::join!(steered, self.node.takes("steer", json!({})));
        steered.unwrap();
        params
    }

    async fn is_at_work(by: By) -> Self {
        let mut session = starts(by, None).await;
        session.sends("h-1").await;
        session.node.reads("h-1").await;
        assert_eq!(session.next().await, BEGAN);
        assert_eq!(session.next().await, heard("h-1"));
        session
    }

    async fn next(&mut self) -> Output {
        self.outputs.recv().await.unwrap()
    }

    fn is_quiet(&mut self) -> bool {
        self.outputs.try_recv().is_err()
    }
}

fn is_over(output: &Output) -> bool {
    let is_event = matches!(output, Output::Event(EventKind::TurnFinished { .. }));
    is_event || matches!(output, Output::TurnFinished { .. })
}

fn plain(output: &Output) -> String {
    let text = format!("{output:?}");
    let mut out = String::new();
    let mut rest = text.as_str();
    while let Some((at, key)) = ["_ms: Some(", "_ms: ", "MessageId("]
        .into_iter()
        .filter_map(|key| Some((rest.find(key)?, key)))
        .min_by_key(|(at, key)| (*at, usize::MAX - key.len()))
    {
        let after = at + key.len();
        out.push_str(&rest[..after]);
        rest = rest[after..].trim_start_matches(|c: char| {
            let is_id = key == "MessageId(" && c.is_ascii_alphanumeric();
            is_id || c.is_ascii_digit()
        });
    }
    out + rest
}

async fn replays(by: By, file: &Path) -> Vec<String> {
    let mut session = starts(by, None).await;
    let lines = fs::read_to_string(file).unwrap();
    let mut out = vec![];
    for line in lines.lines().skip(2) {
        let line: Value = serde_json::from_str(line).unwrap();
        if let Some(method) = line["says"].as_str() {
            let mut params = line["params"].clone();
            params["run"] = 0.into();
            if !matches!(method, "tool" | "tool_done") {
                session.node.notes(method, params).await;
            }
        } else if let Some(method) = line["calls"].as_str() {
            let params = &line["params"];
            let handover = params["handover"].as_str().unwrap_or_default();
            all_is_quiet().await;
            match method {
                "send" => drop(session.sends(handover).await),
                "steer" => {
                    let content = text("More.");
                    let steered = session.agent.steer(handover, &content);
                    let takes = async {
                        let line = session.node.heard.next_line().await.unwrap().unwrap();
                        let asked: Value = serde_json::from_str(&line).unwrap();
                        let answer = json!({"id": asked["id"], "result": {}});
                        session.node.write(answer).await;
                    };
                    tokio::join!(steered, takes).0.unwrap();
                }
                "start" | "what_it_heard" | "stop" => break,
                _ => {}
            }
        }
    }
    all_is_quiet().await;
    while let Ok(output) = session.outputs.try_recv() {
        out.push(plain(&output));
    }
    out
}

#[tokio::test(start_paused = true)]
async fn a_whole_session_makes_the_same_of_each_recording() {
    let folder =
        Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("tests/recordings");
    let mut compared = 0;
    for file in fs::read_dir(folder).unwrap() {
        let file = file.unwrap().path();
        let name = file.file_stem().unwrap().to_string_lossy().into_owned();
        let today = replays(By::Today, &file).await;
        let acp = replays(By::Acp, &file).await;
        assert!(today.len() > 3, "{name}");
        for (at, (today, acp)) in today.iter().zip(&acp).enumerate() {
            assert_eq!(today, acp, "{name}, output {at}");
        }
        assert_eq!(today.len(), acp.len(), "{name}");
        compared += 1;
    }
    assert!(compared > 25);
}

#[tokio::test]
async fn a_message_is_only_heard_once_claude_has_read_it() {
    for by in [By::Today, By::Acp] {
        let mut session = starts(by, None).await;
        let params = session.sends("h-1").await;
        assert_eq!(params["handover"], "h-1");
        assert_eq!(params["content"][0]["text"], "Build it.");
        assert_eq!(session.next().await, BEGAN);
        all_is_quiet().await;
        assert!(session.is_quiet(), "taking it isn't reading it");
        assert!(session.agent.may_begin_what_it_hasnt_read());
        session.node.reads("h-1").await;
        assert_eq!(session.next().await, heard("h-1"));
        assert!(!session.agent.may_begin_what_it_hasnt_read());
    }
}

#[tokio::test]
async fn a_message_claude_refuses_or_never_got_begins_no_turn() {
    for by in [By::Today, By::Acp] {
        for (code, expected) in [
            (Some(-32001), NotSent::Stopped),
            (None, NotSent::Refused("no".into())),
        ] {
            let mut session = starts(by, None).await;
            let (content, choice) = (text("Build it."), choice("sonnet"));
            let refuses = async {
                let send = session.node.hears("send").await;
                let error = json!({"code": code, "message": "no"});
                session
                    .node
                    .write(json!({"id": send["id"], "error": error}))
                    .await;
            };
            let sent = session.agent.send("h-1", &content, &choice);
            assert_eq!(tokio::join!(sent, refuses).0, Err(expected));
            all_is_quiet().await;
            assert!(session.is_quiet());
            assert!(!session.agent.may_begin_what_it_hasnt_read());
        }
    }
}

#[tokio::test]
async fn a_steer_just_as_the_turn_ends_begins_the_next_one_and_is_heard_once() {
    for knows_its_over in [false, true] {
        let mut session = Session::is_at_work(By::Acp).await;
        if knows_its_over {
            session.node.ends_its_turn().await;
            assert!(is_over(&session.next().await));
            let content = text("And test it.");
            let steered = session.agent.steer("h-2", &content);
            let (steered, _) = tokio::join!(steered, session.node.takes("send", json!({})));
            steered.unwrap();
        } else {
            session.steers("h-2").await;
            session.node.ends_its_turn().await;
            assert!(is_over(&session.next().await));
            all_is_quiet().await;
            assert!(session.is_quiet(), "it isn't lost, and isn't heard yet");
            assert!(session.agent.may_begin_what_it_hasnt_read());
        }
        session.node.reads("h-2").await;
        assert_eq!(session.next().await, BEGAN);
        assert_eq!(session.next().await, heard("h-2"));
        session.node.ends_its_turn().await;
        assert!(is_over(&session.next().await));
        all_is_quiet().await;
        assert!(session.is_quiet());
    }
}

#[tokio::test]
async fn a_message_claude_still_holds_comes_back_and_one_its_reading_doesnt() {
    let mut session = Session::is_at_work(By::Acp).await;
    assert_eq!(session.agent.give_back("h-1").await, Ok(GivenBack::Read));

    session.steers("h-2").await;
    let gives = session.node.takes("give_back", json!({"is_back": true}));
    let (given, params) = tokio::join!(session.agent.give_back("h-2"), gives);
    assert_eq!(params["handover"], "h-2");
    assert_eq!(given, Ok(GivenBack::Back));
    assert!(!session.agent.may_begin_what_it_hasnt_read());

    session.steers("h-3").await;
    let reads = async {
        let node = &mut session.node;
        node.takes("give_back", json!({"is_back": false})).await;
        node.reads("h-3").await;
    };
    let (given, ()) = tokio::join!(session.agent.give_back("h-3"), reads);
    assert_eq!(given, Ok(GivenBack::Read));
    assert_eq!(session.next().await, heard("h-3"));
    all_is_quiet().await;
    assert!(session.is_quiet(), "the runner says itself what came back");
}

#[tokio::test]
async fn a_stop_drops_what_claude_holds_before_it_could_go_on_with_it() {
    let mut session = Session::is_at_work(By::Acp).await;
    session.steers("h-2").await;
    let stops = async {
        let node = &mut session.node;
        node.takes("give_back", json!({"is_back": true})).await;
        node.takes("interrupt", json!({})).await;
    };
    assert_eq!(tokio::join!(session.agent.interrupt(), stops).0, Ok(()));
    assert_eq!(session.next().await, Output::Dropped("h-2".into()));
    let failed = json!({"type": "result", "subtype": "error_during_execution", "is_error": true});
    session.node.says(failed).await;
    let Output::Event(EventKind::TurnFinished { end, .. }) = session.next().await else {
        panic!("it isn't over")
    };
    assert_eq!(end, TurnEnd::Interrupted);
}

#[tokio::test]
async fn a_message_sent_again_is_inserted_once() {
    let mut session = Session::is_at_work(By::Acp).await;
    let content = text("Build it.");
    session.agent.steer("h-1", &content).await.unwrap();
    assert_eq!(session.next().await, heard("h-1"));

    session.steers("h-2").await;
    session.agent.steer("h-2", &content).await.unwrap();
    session.node.reads("h-2").await;
    assert_eq!(session.next().await, heard("h-2"));
    assert_eq!(session.next().await, heard("h-2"));
    session.steers("h-3").await;
}

#[tokio::test]
async fn a_message_from_before_a_crash_isnt_inserted_again() {
    let mut session = starts(By::Acp, Some(SESSION)).await;
    let (content, choice) = (text("Build it."), choice("sonnet"));
    let has = json!({"has": ["h-1"], "would_show_the_rest": true});
    let sent = session.agent.send("h-1", &content, &choice);
    let (sent, asked) = tokio::join!(sent, session.node.takes("what_it_heard", has));
    sent.unwrap();
    assert_eq!(asked["session"], SESSION);
    assert_eq!(asked["handovers"], json!(["h-1"]));
    assert_eq!(session.next().await, heard("h-1"));

    let sent = session.agent.send("h-2", &content, &choice);
    let takes = async {
        let has = json!({"has": [], "would_show_the_rest": true});
        session.node.takes("what_it_heard", has).await;
        session.node.takes("send", json!({})).await
    };
    let (sent, params) = tokio::join!(sent, takes);
    sent.unwrap();
    assert_eq!(params["handover"], "h-2");
    assert_eq!(session.next().await, BEGAN);
}

#[tokio::test]
async fn a_step_is_told_before_claude_waits_to_go_on() {
    for by in [By::Today, By::Acp] {
        let mut session = Session::is_at_work(by).await;
        let runs = json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": "t", "name": "Bash", "input": {"command": "ls"}}]}});
        session.node.says(runs).await;
        let done = json!({"id": 7, "method": "tool_done", "params": {"run": 0}});
        session.node.write(done).await;
        session.host.asked.notified().await;
        let Output::Event(EventKind::Step(step)) = session.next().await else {
            panic!("it took no step")
        };
        assert_eq!((step.kind, &*step.subject), (StepKind::Run, "ls"));
        all_is_quiet().await;
        session.host.may_go_on.notify_one();
        let line = session.node.heard.next_line().await.unwrap().unwrap();
        let answer: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            (&answer["id"], &answer["result"]),
            (&json!(7), &Value::Null)
        );
    }
}

#[tokio::test]
async fn claude_ending_in_a_turn_cuts_it_off_and_leaves_nobody_waiting() {
    for (reason, expected) in [
        (json!("It was killed"), "It was killed"),
        (Value::Null, "Claude Code stopped unexpectedly"),
    ] {
        let mut session = Session::is_at_work(By::Acp).await;
        session.steers("h-2").await;
        let ends = async {
            let node = &mut session.node;
            node.takes("give_back", json!({"is_back": false})).await;
            node.notes("closed", json!({"run": 0, "error": reason}))
                .await;
        };
        let (given, ()) = tokio::join!(session.agent.give_back("h-2"), ends);
        assert!(given.is_err());
        assert_eq!(session.next().await, Output::CutOff(expected.into()));
        assert!(session.outputs.recv().await.is_none());
    }
}

#[tokio::test]
async fn a_model_and_an_effort_go_along_with_the_next_message() {
    for by in [By::Today, By::Acp] {
        let mut session = starts(by, None).await;
        let params = session.sends("h-1").await;
        assert_eq!(
            (&params["model"], &params["effort"]),
            (&json!("sonnet"), &Value::Null)
        );
        session.node.reads("h-1").await;
        session.node.ends_its_turn().await;
        while !is_over(&session.next().await) {}
        let chosen = ModelChoice {
            model: "opus".into(),
            effort: Some("high".into()),
        };
        let content = text("Again.");
        let sent = session.agent.send("h-2", &content, &chosen);
        let (sent, params) = tokio::join!(sent, session.node.takes("send", json!({})));
        sent.unwrap();
        assert_eq!(
            (&params["model"], &params["effort"]),
            (&json!("opus"), &json!("high"))
        );
    }
}

#[tokio::test]
async fn what_runs_is_moved_to_the_background_and_stopped_whatever_it_is() {
    for by in [By::Today, By::Acp] {
        let mut session = Session::is_at_work(by).await;
        for has_moved in [true, false] {
            let moves = session
                .node
                .takes("move_to_background", json!({"has_moved": has_moved}));
            let (moved, _) = tokio::join!(session.agent.move_to_background(), moves);
            assert_eq!(moved, Ok(has_moved));
        }
        let tasks = json!([
            {"task_id": "b1", "task_type": "local_bash", "description": "Test"},
            {"task_id": "a1", "task_type": "local_agent", "description": "Look"},
            {"task_id": "w1", "task_type": "local_workflow", "description": "Count"},
        ]);
        let changed =
            json!({"type": "system", "subtype": "background_tasks_changed", "tasks": tasks});
        session.node.says(changed).await;
        let Output::Event(EventKind::Background { tasks }) = session.next().await else {
            panic!("nothing runs")
        };
        for BackgroundTask { id, .. } in tasks {
            let stops = session.node.takes("stop_task", json!({}));
            let (stopped, params) = tokio::join!(session.agent.stop_task(&id), stops);
            assert_eq!((stopped, &params["task"]), (Ok(()), &json!(id)));
        }
        let stops = session.node.takes("stop_task", json!({}));
        let (stopped, params) = tokio::join!(session.agent.stop_task("unlisted"), stops);
        assert_eq!((stopped, &params["task"]), (Ok(()), &json!("unlisted")));
    }
}

#[tokio::test]
async fn output_of_a_command_in_the_background_is_shown_as_it_comes() {
    let folder = TestDir::new();
    let file = folder.join("b1.output");
    fs::write(&file, "one\n10%\r100%\ntwo\r\n").unwrap();
    let mut said = vec![];
    for by in [By::Today, By::Acp] {
        let mut session = Session::is_at_work(by).await;
        for message in [
            json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "t",
                "name": "Bash", "input": {"command": "./dev test", "description": "Test"}}]}}),
            json!({"type": "system", "subtype": "background_tasks_changed", "tasks": [
                {"task_id": "b1", "task_type": "local_bash", "description": "Test"}]}),
            json!({"type": "user", "message": {"content": [{"type": "tool_result",
                "tool_use_id": "t", "content": "It runs"}]},
                "tool_use_result": {"backgroundTaskId": "b1", "backgroundOutputPath": file}}),
        ] {
            session.node.says(message).await;
        }
        let mut its = vec![];
        loop {
            let output = session.next().await;
            its.push(plain(&output));
            if let Output::Live(Live::Background { output, .. }) = output {
                assert_eq!(output, "one\n100%\ntwo");
                break;
            }
        }
        said.push(its);
    }
    assert_eq!(said[0], said[1]);
}

#[tokio::test]
async fn a_session_closes_though_claude_says_so_before_it_answers() {
    for by in [By::Today, By::Acp] {
        let mut session = starts(by, None).await;
        let stops = async {
            let node = &mut session.node;
            let stop = node.hears("stop").await;
            node.notes("closed", json!({"run": 0})).await;
            all_is_quiet().await;
            node.write(json!({"id": stop["id"], "result": {}})).await;
        };
        let (closed, ()) = tokio::join!(session.agent.close(), stops);
        assert_eq!(closed, Ok(()), "{by:?}");
        assert!(session.outputs.recv().await.is_none());
    }
}

#[tokio::test]
async fn whoever_asks_once_claude_has_ended_hears_so_at_once() {
    for by in [By::Today, By::Acp] {
        let mut session = Session::is_at_work(by).await;
        session.node.notes("closed", json!({"run": 0})).await;
        assert!(matches!(session.next().await, Output::CutOff(_)));
        assert!(session.outputs.recv().await.is_none());
        let refuses = async {
            loop {
                let line = session.node.heard.next_line().await.unwrap().unwrap();
                let asked: Value = serde_json::from_str(&line).unwrap();
                let error = json!({"code": -32001, "message": "that thread is not running"});
                let answer = json!({"id": asked["id"], "error": error});
                session.node.write(answer).await;
            }
        };
        let agent = &session.agent;
        let asks = async {
            assert!(agent.stop_task("b1").await.is_err());
            assert!(agent.move_to_background().await.is_err());
            assert!(agent.give_back("h-1").await.is_err());
            assert!(agent.close().await.is_err());
            let content = text("Again.");
            let sent = agent.send("h-2", &content, &choice("opus")).await;
            assert_eq!(sent, Err(NotSent::Stopped), "{by:?}");
        };
        tokio::select! {
            () = asks => {}
            () = refuses => {}
        }
    }
}

#[tokio::test]
async fn a_model_chosen_while_claude_goes_on_by_itself_isnt_lost() {
    for by in [By::Today, By::Acp] {
        let mut session = Session::is_at_work(by).await;
        let content = text("Again.");
        let chosen = choice("opus");
        let sent = session.agent.send("h-2", &content, &chosen);
        let (sent, params) = tokio::join!(sent, session.node.takes("send", json!({})));
        sent.unwrap();
        assert_eq!(params["model"], "opus");
    }
}

#[tokio::test]
async fn a_steer_leaves_the_model_alone_after_a_message_with_another_was_refused() {
    for by in [By::Today, By::Acp] {
        let mut session = Session::is_at_work(by).await;
        let (content, chosen) = (text("Again."), choice("opus"));
        let refuses = async {
            let send = session.node.hears("send").await;
            assert_eq!(send["params"]["model"], "opus");
            let answer = json!({"id": send["id"], "error": {"message": "no"}});
            session.node.write(answer).await;
        };
        let sent = session.agent.send("h-2", &content, &chosen);
        assert!(tokio::join!(sent, refuses).0.is_err());
        assert!(session.steers("h-3").await["model"].is_null());

        let sent = session.agent.send("h-2", &content, &chosen);
        let (sent, params) = tokio::join!(sent, session.node.takes("send", json!({})));
        sent.unwrap();
        assert_eq!(params["model"], "opus");
    }
}

#[tokio::test]
async fn a_message_taken_back_behind_another_never_leaves() {
    let mut session = starts(By::Acp, None).await;
    let (content, choice) = (text("Build it."), choice("sonnet"));
    let agent = &session.agent;
    let node = &mut session.node;
    let mut first = agent.send("h-1", &content, &choice);
    let send = tokio::select! {
        _ = &mut first => panic!("nobody took it yet"),
        send = node.hears("send") => send,
    };
    let second = agent.steer("h-2", &content);
    let takes = async {
        all_is_quiet().await;
        node.write(json!({"id": send["id"], "result": {}})).await;
    };
    let (first, second, given, ()) = tokio::join!(first, second, agent.give_back("h-2"), takes);
    assert_eq!((first, given), (Ok(()), Ok(GivenBack::Back)));
    assert!(second.is_err());
}

#[tokio::test]
async fn known_difference_a_message_with_the_same_model_joins_a_turn_claude_began() {
    for (by, method) in [(By::Today, "send"), (By::Acp, "steer")] {
        let mut session = Session::is_at_work(by).await;
        let (content, choice) = (text("Again."), choice("sonnet"));
        let sent = session.agent.send("h-2", &content, &choice);
        let (sent, _) = tokio::join!(sent, session.node.takes(method, json!({})));
        sent.unwrap();
    }
}

#[tokio::test]
async fn a_message_that_never_left_is_dropped_or_comes_back() {
    for is_taken_back in [false, true] {
        let mut session = starts(By::Acp, Some(SESSION)).await;
        let (content, choice) = (text("Build it."), choice("sonnet"));
        let mut sent = session.agent.send("h-1", &content, &choice);
        let looks = tokio::select! {
            _ = &mut sent => panic!("it doesn't know yet"),
            looks = session.node.hears("what_it_heard") => looks,
        };
        assert!(session.agent.may_begin_what_it_hasnt_read());
        if is_taken_back {
            assert_eq!(session.agent.give_back("h-1").await, Ok(GivenBack::Back));
            let answer = json!({"has": [], "would_show_the_rest": true});
            let answer = json!({"id": looks["id"], "result": answer});
            session.node.write(answer).await;
            assert!(sent.await.is_err());
        } else {
            drop(sent);
            assert_eq!(session.next().await, Output::Dropped("h-1".into()));
        }
        all_is_quiet().await;
        assert!(session.is_quiet());
        assert!(!session.agent.may_begin_what_it_hasnt_read());
    }
}

#[tokio::test]
async fn a_message_goes_out_though_nobody_can_say_what_claude_had_heard() {
    let mut session = starts(By::Acp, Some(SESSION)).await;
    let (content, choice) = (text("Build it."), choice("sonnet"));
    let sent = session.agent.send("h-1", &content, &choice);
    let takes = async {
        let node = &mut session.node;
        let looks = node.hears("what_it_heard").await;
        let error = json!({"message": "it took too long"});
        node.write(json!({"id": looks["id"], "error": error})).await;
        node.takes("send", json!({})).await
    };
    tokio::join!(sent, takes).0.unwrap();
    assert_eq!(session.next().await, BEGAN);
}

async fn both(messages: &[Value]) -> [Vec<Output>; 2] {
    let mut all = [vec![], vec![]];
    for (by, its) in [By::Today, By::Acp].into_iter().zip(&mut all) {
        let mut session = starts(by, None).await;
        session.sends("h-1").await;
        for message in messages {
            session.node.says(message.clone()).await;
        }
        session.node.ends_its_turn().await;
        while its.last().is_none_or(|last| !is_over(last)) {
            its.push(session.next().await);
        }
    }
    all
}

#[tokio::test]
async fn known_difference_a_message_first_heard_with_the_result_isnt_said_to_be_saved() {
    let result = json!({"type": "result", "subtype": "success", "user_message_uuid": "h-1"});
    let is_saved = |all: &[Output]| {
        all.iter().find_map(|output| match output {
            Output::Heard { is_saved, .. } => Some(*is_saved),
            _ => None,
        })
    };
    let [today, acp] = both(&[result]).await;
    assert_eq!(
        (is_saved(&today), is_saved(&acp)),
        (Some(true), Some(false))
    );
}

#[tokio::test]
async fn known_difference_limits_that_didnt_change_arent_told_again() {
    let limits = json!({"type": "rate_limit_event", "rate_limit_info": {"status": "allowed",
        "rateLimitType": "five_hour", "utilization": 0.5, "resetsAt": 1_899_999_999}});
    let told = |all: &[Output]| {
        let told = all
            .iter()
            .filter(|output| matches!(output, Output::Quota(_)));
        told.count()
    };
    let [today, acp] = both(&[limits.clone(), limits]).await;
    assert_eq!((told(&today), told(&acp)), (2, 1));
}

#[tokio::test]
async fn known_difference_a_wake_up_named_by_its_tool_call_has_a_prefix() {
    let result = json!({"type": "tool_result", "tool_use_id": "toolu_1", "content": "ok"});
    let planned = json!({"type": "user", "message": {"content": [result]},
        "tool_use_result": {"scheduledFor": 1_899_999_999_000u64}});
    let id = |all: &[Output]| {
        all.iter().find_map(|output| match output {
            Output::Event(EventKind::WakeUps { wake_ups }) => Some(wake_ups.first()?.id.clone()),
            _ => None,
        })
    };
    let [today, acp] = both(&[planned]).await;
    assert_eq!(id(&today).as_deref(), Some("toolu_1"));
    assert_eq!(id(&acp).as_deref(), Some("wake-up:toolu_1"));
}

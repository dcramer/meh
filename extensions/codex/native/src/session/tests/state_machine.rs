use super::*;
use meh_harness::fuzz_helpers::{Heard, all_is_quiet, dice};
use rand::{RngExt, rngs::StdRng, seq::IndexedRandom};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Does {
    Reads,
    Writes,
    RunsSomething,
    LeavesSomethingRunning,
    IsDoneWithThat,
    GetsHelp,
    HasBeenHelped,
    Asks,
    Ends,
    Fails,
    Dies,
}

impl Does {
    const ALL: [Self; 11] = [
        Self::Reads,
        Self::Writes,
        Self::RunsSomething,
        Self::LeavesSomethingRunning,
        Self::IsDoneWithThat,
        Self::GetsHelp,
        Self::HasBeenHelped,
        Self::Asks,
        Self::Ends,
        Self::Fails,
        Self::Dies,
    ];
}

struct Codex {
    fake: Fake,
    dice: StdRng,
    turns: usize,
    turn: Option<String>,
    unread: Vec<String>,
    read: Arc<Mutex<Vec<String>>>,
    items: usize,
    left: Vec<Value>,
    helpers: usize,
}

impl Codex {
    async fn lives(mut self, mut does: mpsc::UnboundedReceiver<Does>) {
        loop {
            tokio::select! {
                Ok(Some(line)) = self.fake.lines.next_line() => {
                    self.is_asked(serde_json::from_str(&line).unwrap()).await;
                }
                does = does.recv() => match does {
                    None | Some(Does::Dies) => return,
                    Some(does) => self.does(does).await,
                }
            }
        }
    }

    async fn says(&mut self, method: &str, mut params: Value) {
        if params["threadId"].is_null() {
            params["threadId"] = json!("main");
        }
        self.fake
            .say(json!({"method": method, "params": params}))
            .await;
    }

    async fn is_asked(&mut self, message: Value) {
        let (id, params) = (&message["id"], &message["params"]);
        let Some(method) = message["method"].as_str() else {
            return;
        };
        let handover = params["clientUserMessageId"].as_str();
        let handover = handover.unwrap_or_default().to_owned();
        let is_current = self.turn.is_some()
            && [&params["expectedTurnId"], &params["turnId"]]
                .iter()
                .any(|turn| turn.as_str() == self.turn.as_deref());
        let no = json!({"id": id, "error": {"code": INVALID, "message": "no active turn"}});
        match method {
            "turn/start" if self.dice.random_bool(0.1) => self.fake.say(no).await,
            "turn/start" => {
                self.turns += 1;
                let turn = format!("t{}", self.turns);
                let reply = json!({"id": id, "result": {"turn": {"id": turn}}});
                self.unread.push(handover);
                self.turn = Some(turn.clone());
                let started = json!({"turn": {"id": turn}});
                match self.dice.random_range(0..3) {
                    0 => {
                        self.fake.say(reply).await;
                        self.says("turn/started", started).await;
                    }
                    1 => {
                        self.says("turn/started", started).await;
                        self.fake.say(reply).await;
                    }
                    _ => {
                        self.says("turn/started", started).await;
                        self.does(Does::Reads).await;
                        self.does(Does::Ends).await;
                        self.fake.say(reply).await;
                    }
                }
            }
            "turn/steer" if is_current => {
                let reply = json!({"id": id, "result": {"turnId": self.turn}});
                self.unread.push(handover);
                let reads_first = self.dice.random_bool(0.5);
                if reads_first {
                    self.does(Does::Reads).await;
                }
                self.fake.say(reply).await;
            }
            "turn/interrupt" if is_current => {
                self.fake.say(json!({"id": id, "result": {}})).await;
                self.ends("interrupted").await;
            }
            _ => self.fake.say(no).await,
        }
    }

    async fn ends(&mut self, status: &str) {
        if let Some(turn) = self.turn.take() {
            self.unread.clear();
            let turn = json!({"id": turn, "status": status});
            self.says("turn/completed", json!({"turn": turn})).await;
        }
    }

    fn command(&mut self) -> Value {
        self.items += 1;
        json!({"item": {"type": "commandExecution", "id": format!("c{}", self.items),
            "command": "make"}})
    }

    async fn does(&mut self, does: Does) {
        if does == Does::IsDoneWithThat {
            if let Some(command) = self.left.pop() {
                self.says("item/completed", command).await;
            }
            return;
        }
        if does == Does::HasBeenHelped && self.helpers > 0 {
            self.helpers -= 1;
            let helper = json!({"threadId": format!("helper-{}", self.helpers)});
            return self.says("turn/completed", helper).await;
        }
        if self.turn.is_none() {
            return;
        }
        match does {
            Does::Reads => {
                for handover in std::mem::take(&mut self.unread) {
                    self.read.lock().unwrap().push(handover.clone());
                    let item = json!({"type": "userMessage", "id": "u", "clientId": handover});
                    self.says("item/started", json!({"item": item})).await;
                }
            }
            Does::Writes => {
                self.items += 1;
                let id = format!("m{}", self.items);
                let delta = json!({"itemId": id, "delta": "Hi"});
                self.says("item/agentMessage/delta", delta).await;
                let item = json!({"type": "agentMessage", "id": id, "text": "Hi"});
                self.says("item/completed", json!({"item": item})).await;
            }
            Does::RunsSomething => {
                let command = self.command();
                self.says("item/started", command.clone()).await;
                self.says("item/completed", command).await;
            }
            Does::LeavesSomethingRunning => {
                let command = self.command();
                self.left.push(command.clone());
                self.says("item/started", command).await;
            }
            Does::GetsHelp => {
                let helper = json!({"threadId": format!("helper-{}", self.helpers)});
                self.helpers += 1;
                self.says("turn/started", helper).await;
            }
            Does::Asks => {
                self.items += 1;
                let questions = json!([{"id": "a", "question": "?"}, {"id": "b", "question": "!"}]);
                let id = format!("q{}", self.items);
                self.fake
                    .say(json!({"id": id, "method": "item/tool/requestUserInput",
                        "params": {"questions": questions}}))
                    .await;
            }
            Does::Ends => self.ends("completed").await,
            Does::Fails => self.ends("failed").await,
            Does::IsDoneWithThat | Does::HasBeenHelped | Does::Dies => {}
        }
    }
}

#[tokio::test(start_paused = true)]
async fn whatever_happens_codex_hears_each_message_or_hands_it_back() {
    for seed in 0..400 {
        let mut dice = dice(seed);
        let (session, mut outputs, fake, _) = start(None).await;
        let read = Arc::<Mutex<Vec<String>>>::default();
        let (tell, does) = mpsc::unbounded_channel();
        let codex = Codex {
            fake,
            dice: meh_harness::fuzz_helpers::dice(seed ^ 0xc0de),
            turns: 0,
            turn: None,
            unread: vec![],
            read: read.clone(),
            items: 0,
            left: vec![],
            helpers: 0,
        };
        tokio::spawn(codex.lives(does));
        let mut told = Heard::default();
        let mut handed = vec![];
        let mut unsure = vec![];
        for at in 0..dice.random_range(1..60) {
            if dice.random_bool(0.6) {
                all_is_quiet().await;
            }
            told.listen(&mut outputs);
            let handover = format!("h-{at}");
            let text = [Block::text("hello")];
            let waits = told.waits_for(&handed);
            let sent = match dice.random_range(0..6) {
                0 if !told.in_turn && !waits => {
                    all_is_quiet().await;
                    told.listen(&mut outputs);
                    let choice = default_choice();
                    session.send(&handover, &text, &choice).await
                }
                1 | 2 if told.in_turn && !waits => session.steer(&handover, &text).await,
                3 if told.in_turn && dice.random_bool(0.3) => {
                    let _ = session.interrupt().await;
                    continue;
                }
                _ => {
                    if let Some(question) = told.question.take() {
                        let _ = session.answer(question, "yes");
                    }
                    let does = *Does::ALL.choose(&mut dice).unwrap();
                    if does != Does::Dies || dice.random_bool(0.1) {
                        let _ = tell.send(does);
                    }
                    continue;
                }
            };
            match sent {
                Ok(()) => handed.push(handover),
                Err(SessionError::Rpc(RpcError::Closed | RpcError::Unanswered)) => {
                    unsure.push(handover);
                }
                Err(_) => {}
            }
        }
        all_is_quiet().await;
        for does in [Does::Ends, Does::HasBeenHelped, Does::IsDoneWithThat]
            .iter()
            .flat_map(|does| [does; 60])
        {
            let _ = tell.send(*does);
        }
        all_is_quiet().await;
        told.listen(&mut outputs);
        let is_there = !session.peer.is_closed();
        assert!(!told.in_turn, "{seed}: {told:?}");
        if is_there {
            let has_begun = session.state.lock().unwrap().last_finished.is_some();
            assert_eq!(session.can_rest(), has_begun, "{seed}: {told:?}");
            assert!(!told.waits_for(&handed), "{seed}: {told:?} of {handed:?}");
        }
        drop(tell);
        while let Some(output) = outputs.recv().await {
            told.hears(output);
        }
        let read = read.lock().unwrap().clone();
        let known: Vec<_> = read.iter().filter(|it| !unsure.contains(it)).collect();
        let heard: Vec<_> = told
            .heard
            .iter()
            .filter(|it| !unsure.contains(it))
            .collect();
        assert_eq!(
            heard
                .iter()
                .filter(|it| it.starts_with("h-"))
                .collect::<Vec<_>>(),
            known.iter().collect::<Vec<_>>(),
            "{seed}: {told:?}"
        );
        assert!(told.dropped.iter().all(|it| !read.contains(it)), "{seed}");
    }
}

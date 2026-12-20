use super::*;
use crate::harness::odd::{Heard, all_is_quiet, dice};
use rand::{RngExt, rngs::StdRng, seq::IndexedRandom};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Does {
    Reads,
    Writes,
    RunsSomething,
    LeavesSomethingRunning,
    IsDoneWithThat,
    GoesOnByItself,
    Ends,
    Fails,
    AnswersACommand,
    Dies,
}

impl Does {
    const ALL: [Self; 10] = [
        Self::Reads,
        Self::Writes,
        Self::RunsSomething,
        Self::LeavesSomethingRunning,
        Self::IsDoneWithThat,
        Self::GoesOnByItself,
        Self::Ends,
        Self::Fails,
        Self::AnswersACommand,
        Self::Dies,
    ];
}

struct ClaudeCode {
    node: Node,
    run: u64,
    dice: StdRng,
    in_turn: bool,
    unread: Vec<String>,
    read: Arc<Mutex<Vec<String>>>,
    runs: bool,
    count: usize,
}

impl ClaudeCode {
    async fn lives(mut self, mut does: mpsc::UnboundedReceiver<Does>) {
        loop {
            tokio::select! {
                Ok(Some(line)) = self.node.heard.next_line() => {
                    self.is_asked(serde_json::from_str(&line).unwrap()).await;
                }
                does = does.recv() => match does {
                    None => return,
                    Some(Does::Dies) => {
                        let closed = json!({"run": self.run, "error": "it crashed"});
                        self.node.says(json!({"method": "closed", "params": closed})).await;
                        return;
                    }
                    Some(does) => self.does(does).await,
                }
            }
        }
    }

    async fn is_asked(&mut self, message: Value) {
        let params = &message["params"];
        let result = match message["method"].as_str().unwrap_or_default() {
            "send" | "steer" => {
                let handover = params["handover"].as_str().unwrap();
                self.unread.push(handover.to_owned());
                json!({})
            }
            "what_it_heard" => {
                let read = self.read.lock().unwrap();
                let wanted = params["handovers"].as_array().unwrap().iter();
                let has = wanted.filter(|it| read.iter().any(|read| *it == read));
                json!({"has": has.collect::<Vec<_>>(), "would_show_the_rest": true})
            }
            "interrupt" => {
                self.does(Does::Fails).await;
                json!({})
            }
            _ => json!({}),
        };
        if !message["id"].is_null() {
            let reply = json!({"id": message["id"], "result": result});
            self.node.says(reply).await;
        }
    }

    async fn says(&mut self, message: Value) {
        let params = json!({"run": self.run, "message": message});
        self.node
            .says(json!({"method": "message", "params": params}))
            .await;
    }

    async fn asks_the_model(&mut self, names: Value) {
        self.in_turn = true;
        self.says(json!({"type": "system", "subtype": "status", "status": "requesting"}))
            .await;
        self.says(json!({"type": "stream_event", "user_message_uuid": names,
            "event": {"type": "message_start", "message": {"id": "m"}}}))
            .await;
    }

    async fn ends(&mut self, result: Value) {
        self.in_turn = false;
        self.says(result).await;
    }

    async fn uses(&mut self, detail: Value) {
        self.count += 1;
        let id = format!("s{}", self.count);
        let tool = json!({"type": "tool_use", "id": id, "name": "Bash",
            "input": {"command": "make"}});
        self.says(json!({"type": "assistant", "message": {"content": [tool]}}))
            .await;
        let done = json!({"type": "tool_result", "tool_use_id": id, "content": "ok"});
        self.says(json!({"type": "user", "message": {"content": [done]},
            "tool_use_result": detail}))
            .await;
    }

    async fn runs(&mut self, tasks: Value) {
        self.says(
            json!({"type": "system", "subtype": "background_tasks_changed",
            "tasks": tasks}),
        )
        .await;
    }

    async fn does(&mut self, does: Does) {
        let success = json!({"type": "result", "subtype": "success"});
        match does {
            Does::Reads => {
                let Some(handover) = self.unread.pop() else {
                    return;
                };
                self.read.lock().unwrap().push(handover.clone());
                if !self.in_turn {
                    self.says(json!({"type": "system", "subtype": "init"}))
                        .await;
                }
                let names_it = self.dice.random_bool(0.5);
                let names = if names_it {
                    json!(handover)
                } else {
                    Value::Null
                };
                self.asks_the_model(names).await;
            }
            Does::AnswersACommand if !self.in_turn => {
                let Some(handover) = self.unread.pop() else {
                    return;
                };
                self.read.lock().unwrap().push(handover.clone());
                let mut result = success;
                result["user_message_uuids"] = json!([handover]);
                self.ends(result).await;
            }
            Does::GoesOnByItself if !self.in_turn => self.asks_the_model(Value::Null).await,
            Does::IsDoneWithThat if self.runs => {
                self.runs = false;
                self.runs(json!([])).await;
            }
            _ if !self.in_turn => {}
            Does::Writes => {
                let text = json!({"type": "text", "text": "Hi"});
                self.says(json!({"type": "assistant", "message": {"content": [text]}}))
                    .await;
            }
            Does::RunsSomething => self.uses(json!({})).await,
            Does::LeavesSomethingRunning => {
                self.runs = true;
                self.runs(json!([{"task_id": "b", "description": "make"}]))
                    .await;
                self.uses(json!({"backgroundTaskId": "b", "backgroundOutputPath": "/nowhere"}))
                    .await;
            }
            Does::Ends => self.ends(success).await,
            Does::Fails => {
                let failed = json!({"type": "result", "subtype": "error_during_execution",
                    "is_error": true});
                self.ends(failed).await;
            }
            Does::AnswersACommand | Does::GoesOnByItself | Does::IsDoneWithThat | Does::Dies => {}
        }
    }
}

#[tokio::test(start_paused = true)]
async fn whatever_happens_claude_hears_each_message() {
    for seed in 0..400 {
        let mut dice = dice(seed);
        let (claude, mut outputs, node, sidecar) = started().await;
        let read = Arc::<Mutex<Vec<String>>>::default();
        let (tell, does) = mpsc::unbounded_channel();
        let claude_code = ClaudeCode {
            node,
            run: claude.run,
            dice: crate::harness::odd::dice(seed ^ 0xc1),
            in_turn: false,
            unread: vec![],
            read: read.clone(),
            runs: false,
            count: 0,
        };
        tokio::spawn(claude_code.lives(does));
        let mut told = Heard::default();
        let mut handed = vec![];
        let mut died = false;
        let choice = ModelChoice {
            model: "sonnet".into(),
            effort: None,
        };
        for at in 0..dice.random_range(1..60) {
            if dice.random_bool(0.6) {
                all_is_quiet().await;
            }
            told.listen(&mut outputs);
            let handover = format!("h-{at}");
            let text = [Block::text("hello")];
            let waits = told.waits_for(&handed);
            let sent = match dice.random_range(0..6) {
                0 if !told.in_turn && !waits => claude.send(&handover, &text, &choice).await,
                1 | 2 if told.in_turn && !waits => claude.steer(&handover, &text).await,
                3 if told.in_turn && dice.random_bool(0.3) => {
                    let _ = claude.interrupt().await;
                    continue;
                }
                _ => {
                    let does = *Does::ALL.choose(&mut dice).unwrap();
                    if does != Does::Dies || dice.random_bool(0.1) {
                        died |= does == Does::Dies;
                        let _ = tell.send(does);
                    }
                    continue;
                }
            };
            if sent.is_ok() {
                handed.push(handover);
            }
        }
        all_is_quiet().await;
        for does in [Does::Reads, Does::Ends, Does::IsDoneWithThat, Does::Ends] {
            let _ = tell.send(does);
            all_is_quiet().await;
        }
        tokio::time::sleep(2 * GOES_ON_WITHIN).await;
        told.listen(&mut outputs);
        assert!(!told.in_turn, "{seed}: {told:?}");
        if !died {
            assert!(!claude.translator.lock().unwrap().in_turn(), "{seed}");
            assert!(claude.can_rest(), "{seed}: {told:?}");
            assert_eq!(told.heard, *read.lock().unwrap(), "{seed}");
            assert_eq!(told.heard, handed, "{seed}");
        }
        drop((tell, sidecar));
        while let Some(output) = outputs.recv().await {
            told.hears(output);
        }
    }
}

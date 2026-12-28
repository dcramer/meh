use super::*;
use meh_harness::fuzz_helpers::{Heard, all_is_quiet, dice};
use rand::{RngExt, rngs::StdRng, seq::IndexedRandom};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Does {
    Writes,
    Begins,
    IsDoneWithThat,
    SpeaksOfSomethingElse,
    AsksIfItMay,
    Answers,
    IsTooBusy,
    Fails,
    Dies,
}

impl Does {
    const ALL: [Self; 9] = [
        Self::Writes,
        Self::Begins,
        Self::IsDoneWithThat,
        Self::SpeaksOfSomethingElse,
        Self::AsksIfItMay,
        Self::Answers,
        Self::IsTooBusy,
        Self::Fails,
        Self::Dies,
    ];
}

struct Antigravity {
    agy: Agy,
    dice: StdRng,
    asked: Vec<Value>,
    calls: Vec<String>,
    count: usize,
}

impl Antigravity {
    async fn lives(mut self, mut does: mpsc::UnboundedReceiver<Does>) {
        loop {
            tokio::select! {
                Ok(Some(line)) = self.agy.heard.next_line() => {
                    let message: Value = serde_json::from_str(&line).unwrap();
                    match message["method"].as_str() {
                        Some("session/prompt") => self.asked.push(message),
                        Some("session/cancel") => self.is_cancelled().await,
                        _ => {}
                    }
                }
                does = does.recv() => match does {
                    None | Some(Does::Dies) => return,
                    Some(does) => self.does(does).await,
                }
            }
        }
    }

    async fn is_cancelled(&mut self) {
        if self.dice.random_bool(0.5) {
            self.does(Does::Writes).await;
        }
        for asked in std::mem::take(&mut self.asked) {
            let reply = json!({"stopReason": "cancelled"});
            self.agy.answer(&asked, reply).await;
        }
        for _ in 0..self.calls.len() {
            self.does(Does::IsDoneWithThat).await;
        }
    }

    async fn says(&mut self, update: Value) {
        let params = json!({"sessionId": SESSION, "update": update});
        self.agy
            .say(json!({"method": "session/update", "params": params}))
            .await;
    }

    async fn does(&mut self, does: Does) {
        self.count += 1;
        match does {
            Does::IsDoneWithThat => {
                if let Some(call) = self.calls.pop() {
                    self.says(
                        json!({"sessionUpdate": "tool_call_update", "toolCallId": call,
                        "status": "completed"}),
                    )
                    .await;
                }
            }
            Does::SpeaksOfSomethingElse => {
                let update = json!({"sessionUpdate": "usage_update", "used": 1});
                self.says(update).await;
            }
            _ if self.asked.is_empty() => {}
            Does::Writes => self.agy.writes("Hi. ").await,
            Does::Begins => {
                let call = format!("c{}", self.count);
                self.calls.push(call.clone());
                self.says(json!({"sessionUpdate": "tool_call", "toolCallId": call,
                    "title": "Make it", "kind": "execute", "status": "in_progress"}))
                    .await;
            }
            Does::AsksIfItMay => {
                let options = json!([{"optionId": "yes", "kind": "allow_once"}]);
                self.agy
                    .say(
                        json!({"id": self.count, "method": "session/request_permission",
                        "params": {"options": options}}),
                    )
                    .await;
            }
            Does::Answers => {
                let asked = self.asked.remove(0);
                let reply = json!({"stopReason": "end_turn", "usage": {"inputTokens": 1}});
                self.agy.answer(&asked, reply).await;
            }
            Does::IsTooBusy => {
                if self.asked.len() > 1 {
                    let asked = self.asked.pop().unwrap();
                    self.agy.refuse(&asked, INTERNAL, "busy").await;
                }
            }
            Does::Fails => {
                let at = self.dice.random_range(0..self.asked.len());
                let asked = self.asked.remove(at);
                self.agy.refuse(&asked, 1, "it broke").await;
            }
            Does::Dies => {}
        }
    }
}

#[tokio::test(start_paused = true)]
async fn whatever_happens_antigravity_hears_each_message_or_hands_it_back() {
    for seed in 0..400 {
        let mut dice = dice(seed);
        let (session, mut outputs, agy) = started().await;
        let (tell, does) = mpsc::unbounded_channel();
        let antigravity = Antigravity {
            agy,
            dice: meh_harness::fuzz_helpers::dice(seed ^ 0xa9),
            asked: vec![],
            calls: vec![],
            count: 0,
        };
        tokio::spawn(antigravity.lives(does));
        let mut told = Heard::default();
        let mut handed = vec![];
        for at in 0..dice.random_range(1..60) {
            if dice.random_bool(0.6) {
                all_is_quiet().await;
            }
            told.listen(&mut outputs);
            let (handover, text) = (format!("h-{at}"), says("hello"));
            let sent = match dice.random_range(0..6) {
                0 if !told.in_turn => {
                    all_is_quiet().await;
                    session.send(&handover, &text, &choice("", None)).await
                }
                1 | 2 if told.in_turn => session.steer(&handover, &text),
                3 if told.in_turn && dice.random_bool(0.3) => {
                    let _ = session.interrupt();
                    continue;
                }
                _ => {
                    let does = *Does::ALL.choose(&mut dice).unwrap();
                    if does != Does::Dies || dice.random_bool(0.1) {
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
        for _ in 0..60 {
            let _ = tell.send(Does::Answers);
        }
        all_is_quiet().await;
        told.listen(&mut outputs);
        assert!(!told.in_turn, "{seed}: {told:?}");
        if !session.peer.is_closed() {
            assert!(!told.waits_for(&handed), "{seed}: {told:?} of {handed:?}");
            let state = session.state.lock().unwrap();
            assert!(state.asked.is_empty() && !state.takes_no_more, "{seed}");
        }
        drop(tell);
        while let Some(output) = outputs.recv().await {
            told.hears(output);
        }
        let mut settled = [&told.heard[..], &told.dropped].concat();
        let all = settled.len();
        settled.sort();
        settled.dedup();
        assert_eq!(settled.len(), all, "{seed}: {told:?}");
    }
}

use crate::Output;
use meh_proto::{
    event::{EventKind, StepStatus},
    id::QuestionId,
};
use rand::{RngExt, SeedableRng, rngs::StdRng, seq::IndexedRandom};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fmt::Debug, time::Duration};
use tokio::sync::mpsc::UnboundedReceiver;

pub const SEEDS: std::ops::Range<u64> = 0..1_500;
const MOST_MESSAGES: usize = 40;
const HOW_OFTEN_ITS_ODD: f64 = 0.3;

pub async fn all_is_quiet() {
    let only_passes_once_nobody_works = Duration::from_millis(1);
    tokio::time::sleep(only_passes_once_nobody_works).await;
}

pub fn dice(seed: u64) -> StdRng {
    StdRng::seed_from_u64(seed)
}

pub fn conversation(usual: &[Value], dice: &mut StdRng) -> Vec<Value> {
    let many = dice.random_range(1..MOST_MESSAGES);
    let said = (0..many).map(|_| {
        let mut message = usual.choose(dice).unwrap().clone();
        while dice.random_bool(HOW_OFTEN_ITS_ODD) {
            spoil(&mut message, dice);
        }
        message
    });
    said.collect()
}

pub fn spoil(message: &mut Value, dice: &mut StdRng) {
    let goes_deeper = dice.random_bool(0.85);
    match message {
        Value::Object(all) if goes_deeper && !all.is_empty() => {
            let keys: Vec<_> = all.keys().cloned().collect();
            let key = keys.choose(dice).unwrap();
            match dice.random_bool(0.1) {
                true => drop(all.remove(key)),
                false => spoil(&mut all[key], dice),
            }
        }
        Value::Array(all) if goes_deeper && !all.is_empty() => {
            let at = dice.random_range(0..all.len());
            match dice.random_range(0..10) {
                0 => drop(all.remove(at)),
                1 => all.push(all[at].clone()),
                _ => spoil(&mut all[at], dice),
            }
        }
        _ => *message = odd(dice),
    }
}

fn odd(dice: &mut StdRng) -> Value {
    let all = [
        json!(null),
        json!(true),
        json!(false),
        json!(0),
        json!(-1),
        json!(0.5),
        json!(u64::MAX),
        json!(i64::MIN),
        json!(1.7e308),
        json!(""),
        json!(" \n"),
        json!("/work"),
        json!("/work/"),
        json!("é😀\u{2028}\u{0}"),
        json!("99999999999999999999d"),
        json!("Resets in 99999999999999999d9h."),
        json!([]),
        json!([null, [], {}]),
        json!({}),
        json!({"type": {}, "id": []}),
    ];
    all.choose(dice).unwrap().clone()
}

pub fn can_be_passed_on(outputs: &[Output]) {
    for output in outputs {
        match output {
            Output::Event(event) | Output::FormQuestion(event) => comes_through(event),
            Output::TurnFinished {
                end,
                usage,
                counted,
            } => {
                comes_through(end);
                comes_through(usage);
                comes_through(counted);
            }
            Output::Live(live) => comes_through(live),
            Output::Quota(readings) => comes_through(readings),
            _ => {}
        }
    }
}

pub fn comes_through<T: Serialize + DeserializeOwned + PartialEq + Debug>(said: &T) {
    let line = serde_json::to_string(said).unwrap();
    let heard: T = serde_json::from_str(&line).unwrap_or_else(|error| panic!("{error}: {line}"));
    assert_eq!(heard, *said, "{line}");
}

#[derive(Debug, Default)]
pub struct Heard {
    pub in_turn: bool,
    pub heard: Vec<String>,
    pub dropped: Vec<String>,
    pub cut_off: bool,
    pub question: Option<QuestionId>,
    running: BTreeSet<String>,
}

impl Heard {
    pub fn listen(&mut self, outputs: &mut UnboundedReceiver<Output>) {
        while let Ok(output) = outputs.try_recv() {
            self.hears(output);
        }
    }

    pub fn hears(&mut self, output: Output) {
        can_be_passed_on(std::slice::from_ref(&output));
        assert!(!self.cut_off, "{output:?} after it was cut off");
        match output {
            Output::Event(EventKind::TurnStarted) => {
                assert!(!self.in_turn, "began twice");
                self.in_turn = true;
            }
            Output::Event(EventKind::TurnFinished { .. }) | Output::TurnFinished { .. } => {
                assert!(self.in_turn, "ended twice");
                (self.in_turn, self.question) = (false, None);
            }
            Output::Event(EventKind::Asked {
                id, blocks: true, ..
            })
            | Output::FormQuestion(EventKind::Asked {
                id, blocks: true, ..
            }) => self.question = Some(id),
            Output::Event(EventKind::Step(step)) => {
                let is_known = match step.status {
                    StepStatus::Running => !self.running.insert(step.id.clone()),
                    StepStatus::Done | StepStatus::Failed => self.running.remove(&step.id),
                };
                let is_over = step.status != StepStatus::Running;
                assert_eq!(is_known, is_over, "{step:?}");
            }
            Output::Heard { handover, .. } => self.heard.push(handover),
            Output::Dropped(handover) => self.dropped.push(handover),
            Output::CutOff(_) => {
                assert!(self.in_turn, "cut off while it did nothing");
                (self.in_turn, self.cut_off) = (false, true);
            }
            _ => {}
        }
    }

    pub fn waits_for(&self, handed: &[String]) -> bool {
        let is_settled = |it| self.heard.contains(it) || self.dropped.contains(it);
        handed.iter().any(|it| !is_settled(it))
    }
}

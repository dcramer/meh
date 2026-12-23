use super::*;
use serde::de::DeserializeOwned;
use serde_json::{Deserializer as Json, Value, json};
use std::collections::BTreeSet;

const REFERENCE: &str = include_str!("../../../../../../docs/adapters.md");

const ASKED: [&str; 16] = [
    START,
    SAY,
    STEER,
    GIVE_BACK,
    STOP,
    STOP_TASK,
    ANSWER,
    MOVE_TO_BACKGROUND,
    BETWEEN_STEPS,
    WHO,
    OPEN,
    MODELS,
    ASK,
    WHAT_IT_HEARD,
    FILES,
    LIMITS,
];

fn has_all_of(said: &Value, read: &Value) -> bool {
    match (said, read) {
        (Value::Object(said), Value::Object(read)) => {
            let mut all = said.iter();
            all.all(|(name, its)| read.get(name).is_some_and(|read| has_all_of(its, read)))
        }
        (Value::Array(said), Value::Array(read)) => {
            let mut both = said.iter().zip(read);
            said.len() == read.len() && both.all(|(said, read)| has_all_of(said, read))
        }
        (Value::Number(said), Value::Number(read)) => said.as_f64() == read.as_f64(),
        _ => said == read,
    }
}

fn is_a<T: Serialize + DeserializeOwned>(said: &Value) {
    let read: T = serde_json::from_value(said.clone()).unwrap_or_else(|why| {
        panic!("{why}: {said}");
    });
    let read = serde_json::to_value(read).unwrap();
    assert!(has_all_of(said, &read), "meh reads {read}, not {said}");
}

fn is_nothing(said: &Value) {
    assert!(said.is_null() || *said == json!({}), "{said}");
}

fn is_asked_as_meh_does(method: &str, asked: &Value, answer: &Value) {
    match method {
        START => (is_a::<Start>(asked), is_a::<Started>(answer)),
        SAY => (is_a::<Say>(asked), is_nothing(answer)),
        STEER => (is_a::<Steer>(asked), is_nothing(answer)),
        GIVE_BACK => (is_a::<GiveBack>(asked), is_a::<GivenBack>(answer)),
        STOP | BETWEEN_STEPS => (is_nothing(asked), is_nothing(answer)),
        STOP_TASK => (is_a::<StopTask>(asked), is_nothing(answer)),
        ANSWER => (is_a::<Answer>(asked), is_nothing(answer)),
        MOVE_TO_BACKGROUND => (is_nothing(asked), is_a::<Moved>(answer)),
        WHO => (is_nothing(asked), is_a::<IsIn>(answer)),
        OPEN => (is_a::<Open>(asked), is_nothing(answer)),
        MODELS => (is_nothing(asked), is_a::<Models>(answer)),
        ASK => (is_a::<Ask>(asked), is_a::<Replied>(answer)),
        WHAT_IT_HEARD => (is_a::<WhatItHeard>(asked), is_a::<ItHeard>(answer)),
        FILES => (is_a::<FilesOf>(asked), is_a::<Files>(answer)),
        LIMITS => (is_nothing(asked), is_a::<Left>(answer)),
        odd => panic!("meh never asks for {odd}"),
    };
}

fn all_it_can_say() -> BTreeSet<String> {
    let why = serde_json::from_value::<Said>(json!({"method": "?"})).unwrap_err();
    let why = why.to_string();
    let (_, all) = why.split_once("expected one of ").unwrap();
    let names = all.split(", ").map(|name| name.trim_matches('`'));
    names.map(str::to_owned).collect()
}

#[test]
fn the_reference_has_each_message_as_meh_reads_it() {
    let blocks = REFERENCE.split("```json\n").skip(1);
    let blocks = blocks.map(|rest| rest.split_once("```").unwrap().0);
    let (mut asked, mut said) = (BTreeSet::new(), BTreeSet::new());
    for block in blocks {
        let all = Json::from_str(block).into_iter::<Value>();
        let all: Vec<_> = all.map(|its| its.expect(block)).collect();
        for (at, its) in all.iter().enumerate() {
            let Some(method) = its["method"].as_str() else {
                assert!(its.get("result").is_some() || its["error"]["code"].is_i64());
                continue;
            };
            match all.get(at + 1).and_then(|next| next.get("result")) {
                Some(answer) => {
                    is_asked_as_meh_does(method, &its["params"], answer);
                    asked.insert(method.to_owned());
                }
                None => {
                    is_a::<Said>(its);
                    said.insert(method.to_owned());
                }
            }
        }
    }
    assert_eq!(asked, ASKED.map(str::to_owned).into());
    assert_eq!(said, all_it_can_say());
}

#[test]
fn the_reference_says_what_each_code_means() {
    for (code, its) in [
        (NOT_SIGNED_IN, "Nobody is signed in"),
        (SESSION_GONE, "The session is gone"),
        (NEVER, "Never"),
        (STOPPED, "Stopped"),
        (UNSURE, "Unsure"),
    ] {
        assert!(REFERENCE.contains(&format!("- **`{code}`: {its}")), "{its}");
    }
}

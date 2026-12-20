use super::*;
use meh_proto::event::TurnEnd;
use serde_json::{Value, json};

fn turn(kinds: &[Value]) -> Vec<Event> {
    let events = kinds.iter().enumerate().map(|(seq, kind)| {
        let mut event = json!({"seq": seq, "at_ms": seq});
        let fields = kind.as_object().unwrap().clone();
        event.as_object_mut().unwrap().extend(fields);
        serde_json::from_value(event).unwrap()
    });
    events.collect()
}

fn id() -> String {
    "0".repeat(26)
}

fn text(said: &str) -> Value {
    json!([{"type": "text", "text": said}])
}

fn says(said: &str) -> Value {
    json!({"kind": "agent_message", "id": id(), "content": text(said)})
}

fn over(end: &str) -> Value {
    json!({"kind": "wait_over", "id": id(), "end": end, "note": "60 minutes passed."})
}

fn message(is_queued: bool) -> Value {
    json!({"kind": "user_message", "id": id(), "content": text("Go on"), "device": null, "queued": is_queued})
}

fn starts() -> Value {
    json!({"kind": "turn_started"})
}

#[test]
fn a_turn_that_news_began_may_end_with_nothing_for_you() {
    let nothing = says(NOTHING_FOR_YOU);
    let picture = json!([{"type": "image", "mime": "image/png", "data": {"base64": ""}}]);
    let shows = json!({"kind": "agent_message", "id": id(), "content": picture});
    let replies = json!({"kind": "replied", "id": id(), "content": text("Done.")});
    let asks =
        json!({"kind": "asked", "id": id(), "question": "Which?", "choices": [], "pick": null});
    let answers = json!({"kind": "answered", "id": id(), "answer": "A", "device": id()});
    let delivered = json!({"kind": "delivered", "messages": [id()]});
    let compacts = json!({"kind": "compacted"});
    let timer = over("happened");
    #[rustfmt::skip]
    let cases = [
        ("it says so", vec![timer.clone(), starts(), nothing.clone()], true),
        ("in its own way", vec![timer.clone(), starts(), says("**nothing for you**")], true),
        ("it says no word", vec![timer.clone(), starts()], true),
        ("it says so last", vec![timer.clone(), starts(), says("I'll look."), nothing.clone()], true),
        ("it says more after", vec![timer.clone(), starts(), nothing.clone(), says("It broke.")], false),
        ("it says something", vec![timer.clone(), starts(), says("It's merged.")], false),
        ("it says something with it", vec![timer.clone(), starts(), says("Nothing for you. It broke.")], false),
        ("it shows something", vec![timer.clone(), starts(), shows], false),
        ("it replies", vec![timer.clone(), starts(), replies, nothing.clone()], false),
        ("it asks", vec![timer.clone(), starts(), asks, nothing.clone()], false),
        ("it's answered", vec![timer.clone(), starts(), answers, nothing.clone()], false),
        ("someone asked", vec![message(false), starts(), nothing.clone()], false),
        ("someone joins in", vec![timer.clone(), starts(), message(false), nothing.clone()], false),
        ("a queued message comes", vec![timer.clone(), starts(), delivered, nothing.clone()], false),
        ("a message waits for the next turn", vec![timer, starts(), message(true), nothing.clone()], true),
        ("it began by itself", vec![starts(), nothing], true),
        ("it began by itself and says no word", vec![starts()], false),
        ("it was called off", vec![over("cancelled"), starts()], false),
        ("it only made room", vec![starts(), compacts], false),
    ];
    for (case, kinds, expected) in cases {
        assert_eq!(had_nothing_for_you(&turn(&kinds)), expected, "{case}");
    }
}

#[test]
fn what_an_agent_is_told_to_say_is_what_counts() {
    assert!(NOBODY_ASKED.contains(NOTHING_FOR_YOU));
}

#[test]
fn an_end_from_before_this_was_saved_can_still_be_read() {
    let old = json!({"kind": "turn_finished", "outcome": "finished", "usage": {"input": 0, "output": 0, "cache_read": 0, "cache_write": 0}});
    let [event] = turn(&[old]).try_into().unwrap();
    let EventKind::TurnFinished {
        end,
        nothing_for_you,
        ..
    } = event.kind
    else {
        panic!("{event:?}");
    };
    assert_eq!((end, nothing_for_you), (TurnEnd::Finished, false));
}

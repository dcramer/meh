use super::*;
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
fn a_turn_that_news_began_stays_quiet_while_still_waiting_or_silent() {
    let picture = json!([{"type": "image", "mime": "image/png", "data": {"base64": ""}}]);
    let shows = json!({"kind": "agent_message", "id": id(), "content": picture});
    let replies = json!({"kind": "replied", "id": id(), "content": text("Done.")});
    let asks =
        json!({"kind": "asked", "id": id(), "question": "Which?", "choices": [], "pick": null});
    let answers = json!({"kind": "answered", "id": id(), "answer": "A", "device": id()});
    let thread_answers = json!({"kind": "answered", "id": id(), "answer": "A", "device": id(), "from": {"thread": id(), "title": "Parent"}});
    let delivered = json!({"kind": "delivered", "messages": [id()]});
    let goal_edited = json!({"kind": "goal_edited", "id": id(), "text": "Ship it"});
    let goal_resumed = json!({"kind": "goal_resumed", "id": id()});
    let shown = json!({"kind": "shown", "by": "show", "content": text("Chart")});
    let shown_artifact = json!({"kind": "shown", "by": "artifact", "content": text("Artifact")});
    let suggested = json!({"kind": "suggested", "id": id(), "title": "Next", "why": "Follow up", "prompt": "Do it"});
    let screen =
        json!({"kind": "screen_used", "by": "browser", "id": "1", "title": "App", "content": []});
    let split = json!({"kind": "thread_split_off", "thread": id(), "title": "Other"});
    let subthread = json!({"kind": "subthread_finished", "thread": id(), "title": "Review", "summary": "Looks good.", "end": "finished"});
    let compacts = json!({"kind": "compacted"});
    let timer = over("happened");
    #[rustfmt::skip]
    let cases = [
        ("still waiting with narration", vec![timer.clone(), starts(), says("Still waiting.")], false, true, true),
        ("still waiting with no text", vec![timer.clone(), starts()], false, true, true),
        ("subthread finished and still waiting", vec![subthread.clone(), starts(), says("Started next slice.")], false, true, true),
        ("says no word on news at rest", vec![timer.clone(), starts()], false, false, true),
        ("subthread finished with no word at rest", vec![subthread.clone(), starts()], false, false, true),
        ("uses a screen during a silent wake-up", vec![timer.clone(), starts(), screen.clone()], false, false, true),
        ("late screen_used before next silent wake-up", vec![screen, timer.clone(), starts()], false, false, true),
        ("agent-planned wake-up while still waiting", vec![starts(), says("Still waiting.")], true, true, true),
        ("agent-planned wake-up silent at rest", vec![starts()], true, false, true),
        ("agent-planned wake-up speaks at rest", vec![starts(), says("Done.")], true, false, false),
        ("says something at rest", vec![timer.clone(), starts(), says("It's merged.")], false, false, false),
        ("shows an image at rest", vec![timer.clone(), starts(), shows], false, false, false),
        ("it replies while waiting", vec![timer.clone(), starts(), replies], false, true, false),
        ("it asks while waiting", vec![timer.clone(), starts(), asks], false, true, false),
        ("it shows a card while waiting", vec![timer.clone(), starts(), shown], false, true, false),
        ("it creates an artifact during a silent wake-up", vec![timer.clone(), starts(), shown_artifact], false, false, true),
        ("it suggests a thread while waiting", vec![timer.clone(), starts(), suggested], false, true, false),
        ("it splits off a thread while waiting", vec![timer.clone(), starts(), split], false, true, false),
        ("the person answered", vec![timer.clone(), starts(), answers], false, true, false),
        ("a thread answered and still waiting", vec![timer.clone(), thread_answers, starts(), says("Ok.")], false, true, true),
        ("someone asked", vec![message(false), starts()], true, true, false),
        ("someone joins in", vec![timer.clone(), starts(), message(false)], true, true, false),
        ("a queued message comes", vec![timer.clone(), starts(), delivered], true, true, false),
        ("the person edited the goal", vec![timer.clone(), starts(), goal_edited], true, true, false),
        ("the person resumed the goal", vec![timer.clone(), starts(), goal_resumed], true, true, false),
        ("a message waits for the next turn", vec![timer.clone(), starts(), message(true)], false, true, true),
        ("resumed user turn with wait is not quiet", vec![starts(), says("Watching checks.")], false, true, false),
        ("it began by itself and says no word without wake", vec![starts()], false, false, false),
        ("it was called off", vec![over("cancelled"), starts()], false, true, false),
        ("it only made room", vec![starts(), compacts], false, false, false),
    ];
    for (case, kinds, is_wake_up, still_waiting, expected) in cases {
        assert_eq!(
            is_quiet_turn(&turn(&kinds), is_wake_up, still_waiting),
            expected,
            "{case}"
        );
    }
}

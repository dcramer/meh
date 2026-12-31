use crate::replay::{BEGAN_MS, Case, cases};
use meh_harness::fuzz_helpers as odd;
use rand::RngExt;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

static USUAL: LazyLock<Vec<Value>> = LazyLock::new(|| {
    let steps = cases().into_iter().flat_map(|case| case.steps);
    let said = steps.filter_map(|mut step| match step.get_mut("message") {
        Some(message) => Some(message.take()),
        None => Some(step.get_mut("params")?.get_mut("message")?.take()),
    });
    said.filter(|message| !message.is_null()).collect()
});

pub fn case(seed: u64) -> Case {
    let mut dice = odd::dice(seed);
    let planned = json!([{"id": "planned", "prompt": "Look again", "next_fire_at": BEGAN_MS,
        "recurring": false, "on_disk": true}]);
    let mut on_disk = planned.clone();
    on_disk[0]["id"] = "on disk".into();
    let mut steps = vec![json!({"new": {"folder": "/work", "session": "one",
        "has_no_plans": seed % 2 == 0, "thinks_in_notes": seed % 3 == 0}})];
    let mut now_ms = BEGAN_MS;
    let mut names = Names::default();
    for (at, mut message) in odd::conversation(&USUAL, &mut dice).into_iter().enumerate() {
        now_ms += dice.random_range(0..2000);
        match dice.random_range(0..12) {
            0 => steps.push(json!({"begin_after": at / 9})),
            1 => {
                now_ms += 120_000;
                steps.push(json!({"late": now_ms}));
            }
            2 => steps.push(json!({"did_not_go_on": true})),
            3 => {
                let odd = odd::conversation(std::slice::from_ref(&planned), &mut dice);
                steps.extend(have_own_names(&odd[0]).then(|| json!({"plans": odd[0]})));
            }
            4 => {
                steps.push(json!({"interrupting": true}));
                steps.push(json!({"on_disk": on_disk}));
            }
            5 => steps.push(json!({"handed": "h-1"})),
            _ => {}
        }
        if is_malformed(&message) || !names.is_new_wake_up(&message) {
            continue;
        }
        names.make_unique(&mut message);
        steps.push(json!({"message": message, "now_ms": now_ms}));
    }
    steps.push(json!({"did_not_go_on": true}));
    Case {
        name: format!("seed {seed}"),
        is_recorded: false,
        is_odd: true,
        steps,
    }
}

fn is_malformed(message: &Value) -> bool {
    let event = &message["event"];
    let is_part = event["delta"]["type"].is_string();
    let is_delta = event["type"] == "content_block_delta";
    let is_nowhere = (is_part || is_delta) && !(is_delta && event["index"].is_u64());
    let is_unknown = !event.is_null() && !event["type"].is_string();
    let tasks = message["tasks"].as_array().map_or(&[][..], Vec::as_slice);
    let ids: HashSet<_> = tasks.iter().map(|task| task["task_id"].as_str()).collect();
    let is_repeated = ids.len() < tasks.len();
    let mut tasks = tasks.iter();
    let is_unnamed = tasks.any(|task| !task["description"].is_string());
    let is_out_of_range = message.to_string().contains(&u64::MAX.to_string());
    is_nowhere || is_unknown || is_repeated || is_unnamed || is_out_of_range
}

fn have_own_names(planned: &Value) -> bool {
    let planned = planned.as_array().map_or(&[][..], Vec::as_slice);
    let mut names = HashSet::new();
    planned.iter().all(|it| names.insert(it["id"].as_str()))
}

#[derive(Default)]
struct Names {
    many: usize,
    now: HashMap<String, String>,
    wake_ups: HashSet<String>,
}

impl Names {
    fn is_new_wake_up(&mut self, message: &Value) -> bool {
        let result = &message["tool_use_result"];
        if result["scheduledFor"].is_null() && result["nextFireAt"].is_null() {
            return true;
        }
        let call = &message["message"]["content"][0]["tool_use_id"];
        let id = result["id"].as_str().or_else(|| call.as_str());
        id.is_none_or(|id| self.wake_ups.insert(id.to_owned()))
    }

    fn make_unique(&mut self, message: &mut Value) {
        let blocks = message.pointer_mut("/message/content");
        for block in blocks.and_then(Value::as_array_mut).into_iter().flatten() {
            if block["type"] == "tool_use"
                && let Some(id) = block["id"].as_str()
            {
                self.many += 1;
                let name = format!("{id}-{}", self.many);
                self.now.insert(id.to_owned(), name);
            }
            for key in ["id", "tool_use_id"] {
                self.rename(block.get_mut(key));
            }
        }
        for key in ["parent_tool_use_id", "tool_use_id"] {
            self.rename(message.get_mut(key));
        }
    }

    fn rename(&self, id: Option<&mut Value>) {
        if let Some(id) = id
            && let Some(name) = id.as_str().and_then(|id| self.now.get(id))
        {
            *id = name.clone().into();
        }
    }
}

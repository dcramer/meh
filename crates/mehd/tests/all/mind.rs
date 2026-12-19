use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub enum Does {
    Says(String),
    Uses(String, Value),
}

impl Does {
    pub fn uses(tool: &str, input: Value) -> Self {
        Self::Uses(tool.to_owned(), input)
    }
}

pub type Step = Box<dyn Fn(&str) -> Does + Send>;

struct Plan {
    when_told: String,
    steps: Vec<Step>,
}

#[derive(Clone, Default)]
pub struct Mind(Arc<Mutex<Vec<Plan>>>);

impl Mind {
    pub fn plans(&self, when_told: &str, steps: Vec<Step>) {
        let when_told = when_told.to_owned();
        self.0.lock().unwrap().push(Plan { when_told, steps });
    }

    pub fn does(&self, request: &Value) -> Does {
        let (told, tools_done) = last_told(request);
        let plans = self.0.lock().unwrap();
        let plan = plans
            .iter()
            .find(|plan| told.iter().any(|told| told.starts_with(&plan.when_told)));
        if let Some(plan) = plan {
            let step = plan.steps.get(tools_done).expect("a step for each tool");
            return step(&request.to_string());
        }
        let use_this = told.iter().find_map(|told| told.strip_prefix("Use "));
        match use_this.and_then(|asked| asked.split_once(' ')) {
            Some((name, input)) if tools_done == 0 => {
                Does::uses(name, serde_json::from_str(input).unwrap())
            }
            _ => Does::Says("Done.".to_owned()),
        }
    }
}

fn is_done(of: &Value) -> bool {
    let kind = of["type"].as_str();
    kind.is_some_and(|kind| ["tool_result", "function_call_output"].contains(&kind))
}

fn last_told(request: &Value) -> (Vec<String>, usize) {
    let sent = request["messages"]
        .as_array()
        .or(request["input"].as_array());
    let mut tools_done = 0;
    for item in sent.into_iter().flatten().rev() {
        let parts = item["content"].as_array().into_iter().flatten();
        let done = parts.clone().chain([item]).filter(|of| is_done(of)).count();
        tools_done += done;
        if done > 0 || item["role"] != "user" {
            continue;
        }
        let told = parts.filter_map(|part| part["text"].as_str());
        let by_a_person = told.filter(|told| !told.starts_with('<'));
        let told: Vec<_> = by_a_person.map(str::to_owned).collect();
        if !told.is_empty() {
            return (told, tools_done);
        }
    }
    (vec![], tools_done)
}

#[test]
fn a_plan_goes_on_from_the_tools_done_since_it_was_told() {
    let mind = Mind::default();
    let finds = |request: &str| Does::Says(request.contains("heron").to_string());
    mind.plans(
        "Fix it",
        vec![
            Box::new(|_| Does::uses("Read", json!({"file_path": "calc.py"}))),
            Box::new(finds),
        ],
    );
    let told = |text: &str| json!({"role": "user", "content": [{"type": "text", "text": text}]});
    let done = |text: &str| {
        json!({"role": "user", "content": [
        {"type": "tool_result", "content": text}, {"type": "text", "text": "Tool loaded."}]})
    };
    let first = json!({"messages": [told("Fix it now")]});
    assert!(matches!(mind.does(&first), Does::Uses(name, _) if name == "Read"));
    let then = json!({"messages": [done("old"), told("Fix it now"), done("heron")]});
    assert!(matches!(mind.does(&then), Does::Says(said) if said == "true"));
    let by_codex = json!({"input": [told("Fix it now"), {"type": "function_call_output"}]});
    assert!(matches!(mind.does(&by_codex), Does::Says(said) if said == "false"));
    let other = json!({"messages": [told("Fix it now"), done("heron"), told("Thanks")]});
    assert!(matches!(mind.does(&other), Does::Says(said) if said == "Done."));
}

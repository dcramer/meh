use crate::mcp::Hidden;
use meh_link::{
    api::tools::{Claim, ConnectorTool, ConnectorTools, Kind, Parameter},
    icons::sum_of,
};
use serde_json::Value;

const MOST_TOOLS: usize = 1000;
const MOST_TAKEN: usize = 50;
const MOST_CHOICES: usize = 20;
const LONGEST_NAME: usize = 200;
const LONGEST_CHOICE: usize = 100;
const LONGEST_ABOUT_A_TOOL: usize = 4000;
const LONGEST_ABOUT_WHAT_IT_TAKES: usize = 500;
const MOST_TEXT: usize = 1024 * 1024;
const MOST_STEPS_TO_A_KIND: usize = 4;

pub fn described(definitions: &[Value]) -> ConnectorTools {
    let mut left = MOST_TEXT;
    let named = definitions.iter().filter(|it| it["name"].is_string());
    let tools = named.take(MOST_TOOLS).map(|definition| {
        let tool = tool(definition);
        let size = serde_json::to_vec(&tool).map_or(usize::MAX, |its| its.len());
        match left.checked_sub(size) {
            Some(rest) => {
                left = rest;
                tool
            }
            None => ConnectorTool {
                name: tool.name,
                claims: tool.claims,
                is_shortened: true,
                ..ConnectorTool::default()
            },
        }
    });
    let tools: Vec<_> = tools.collect();
    let sum = sum_of(&serde_json::to_vec(&tools).unwrap_or_default());
    ConnectorTools { sum, tools }
}

pub fn hide(described: &mut ConnectorTools, hidden: &Hidden) {
    for tool in &mut described.tools {
        tool.about = hidden.out_of(&tool.about);
        for its in &mut tool.takes {
            its.about = hidden.out_of(&its.about);
            for choice in &mut its.choices {
                *choice = hidden.out_of(choice);
            }
        }
    }
}

fn tool(definition: &Value) -> ConnectorTool {
    let takes = takes(&definition["inputSchema"]);
    ConnectorTool {
        name: text(&definition["name"], LONGEST_NAME),
        about: text(&definition["description"], LONGEST_ABOUT_A_TOOL),
        is_shortened: takes.len() > MOST_TAKEN,
        takes: takes.into_iter().take(MOST_TAKEN).collect(),
        claims: claims(&definition["annotations"]),
    }
}

fn claims(annotations: &Value) -> Claim {
    let says = |hint: &str| annotations[hint].as_bool();
    match (says("readOnlyHint"), says("destructiveHint")) {
        (Some(true), _) => Claim::OnlyReads,
        (_, Some(true)) => Claim::CanDelete,
        (None, None) => Claim::Nothing,
        _ => Claim::CanChange,
    }
}

fn takes(schema: &Value) -> Vec<Parameter> {
    let required = schema["required"].as_array();
    let is_required = |name: &str| required.is_some_and(|all| all.iter().any(|it| it == name));
    let all = schema["properties"].as_object().into_iter().flatten();
    let mut all: Vec<_> = all
        .map(|(name, its)| {
            let is = what_it_is(its, schema);
            let about = [its, is].map(|it| &it["description"]);
            let about = about.into_iter().find(|about| about.is_string());
            Parameter {
                name: cut(name, LONGEST_NAME),
                kind: kind(is),
                about: text(about.unwrap_or_default(), LONGEST_ABOUT_WHAT_IT_TAKES),
                is_optional: !is_required(name),
                choices: choices(is),
            }
        })
        .collect();
    all.sort_by_key(|its| its.is_optional);
    all
}

fn what_it_is<'a>(its: &'a Value, schema: &'a Value) -> &'a Value {
    let mut is = its;
    for _ in 0..MOST_STEPS_TO_A_KIND {
        let either = ["anyOf", "oneOf", "allOf"].map(|key| is[key].as_array());
        let either = either.into_iter().flatten().next();
        let within = is["$ref"].as_str().and_then(|to| to.strip_prefix('#'));
        let next = match (within, either) {
            (Some(within), _) => schema.pointer(within),
            (None, Some(either)) => {
                let mut either = either.iter().filter(|it| it["type"] != "null");
                either.next().filter(|_| either.next().is_none())
            }
            (None, None) => None,
        };
        let Some(next) = next else { break };
        is = next;
    }
    is
}

fn kind(is: &Value) -> Kind {
    let one = match &is["type"] {
        Value::Array(several) => {
            let mut several = several.iter().filter(|it| *it != "null");
            let first = several.next().and_then(Value::as_str);
            first.filter(|_| several.next().is_none())
        }
        one => one.as_str(),
    };
    match one {
        Some("string") => Kind::Text,
        Some("number" | "integer") => Kind::Number,
        Some("boolean") => Kind::YesOrNo,
        Some("array") => Kind::List,
        Some("object") => Kind::Object,
        None if is["enum"][0].is_string() => Kind::Text,
        _ => Kind::Unsaid,
    }
}

fn choices(is: &Value) -> Vec<String> {
    let among = [&is["enum"], &is["items"]["enum"]];
    let among = among.into_iter().filter_map(Value::as_array).flatten();
    let said = among.filter(|it| !it.is_null()).map(|it| match it {
        Value::String(it) => cut(it, LONGEST_CHOICE),
        other => cut(&other.to_string(), LONGEST_CHOICE),
    });
    let mut said: Vec<_> = said.take(MOST_CHOICES + 1).collect();
    if said.len() > MOST_CHOICES {
        said[MOST_CHOICES] = "…".into();
    }
    said
}

fn text(value: &Value, longest: usize) -> String {
    cut(value.as_str().unwrap_or_default().trim(), longest)
}

fn cut(text: &str, longest: usize) -> String {
    match text.char_indices().nth(longest) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn one(definition: &Value) -> ConnectorTool {
        described(std::slice::from_ref(definition)).tools.remove(0)
    }

    #[test]
    fn a_tool_is_told_by_what_it_does_and_takes() {
        let issue = one(&json!({
            "name": "update_issue",
            "description": "  Change an issue.\n\nUse it to resolve one. ",
            "annotations": {"readOnlyHint": false, "destructiveHint": false},
            "inputSchema": {
                "type": "object",
                "required": ["issue", "status"],
                "$defs": {"Status": {"type": "string", "enum": ["resolved", "ignored"]}},
                "properties": {
                    "assignee": {"anyOf": [{"type": "string"}, {"type": "null"}], "description": "Who"},
                    "count": {"type": ["integer", "null"]},
                    "issue": {"type": "string", "description": "Its short ID"},
                    "loud": {"type": "boolean"},
                    "odd": {"type": ["string", "number"]},
                    "status": {"$ref": "#/$defs/Status", "description": "What it becomes"},
                    "tags": {"type": "array", "items": {"enum": ["a", 1]}},
                    "within": {"type": "object"},
                },
            },
        }));
        assert_eq!(issue.about, "Change an issue.\n\nUse it to resolve one.");
        assert_eq!(issue.claims, Claim::CanChange);
        let takes = |name: &str| issue.takes.iter().find(|its| its.name == name).unwrap();
        let first: Vec<_> = issue.takes[..2].iter().map(|its| &its.name).collect();
        assert_eq!(first, ["issue", "status"], "what it needs comes first");
        assert_eq!(takes("status").choices, ["resolved", "ignored"]);
        assert_eq!(takes("status").about, "What it becomes");
        assert_eq!(takes("tags").choices, ["a", "1"]);
        assert_eq!(takes("assignee").about, "Who");
        let kinds = [
            ("assignee", Kind::Text),
            ("count", Kind::Number),
            ("loud", Kind::YesOrNo),
            ("odd", Kind::Unsaid),
            ("status", Kind::Text),
            ("tags", Kind::List),
            ("within", Kind::Object),
        ];
        for (name, kind) in kinds {
            assert_eq!(takes(name).kind, kind, "{name}");
        }
        assert!(takes("loud").is_optional && !takes("issue").is_optional);
    }

    #[test]
    fn only_what_the_server_says_is_a_claim() {
        let claims = |hints: Value| one(&json!({"name": "a", "annotations": hints})).claims;
        assert_eq!(claims(json!({"readOnlyHint": true})), Claim::OnlyReads);
        let both = json!({"readOnlyHint": true, "destructiveHint": true});
        assert_eq!(claims(both), Claim::OnlyReads);
        assert_eq!(claims(json!({"destructiveHint": true})), Claim::CanDelete);
        assert_eq!(claims(json!({"readOnlyHint": false})), Claim::CanChange);
        assert_eq!(claims(json!({"readOnlyHint": "yes"})), Claim::Nothing);
        assert_eq!(claims(json!({"title": "A"})), Claim::Nothing);
        assert_eq!(claims(Value::Null), Claim::Nothing);
    }

    #[test]
    fn odd_definitions_are_no_trouble() {
        let itself = json!({
            "name": "loop",
            "inputSchema": {"properties": {"a": {"$ref": "#/properties/a"}, "b": 7, "c": true}},
        });
        assert_eq!(one(&itself).takes.len(), 3);
        for schema in [json!(null), json!("no"), json!({"properties": [1]})] {
            let odd = one(&json!({"name": "a", "description": 4, "inputSchema": schema}));
            assert_eq!(odd.takes, []);
        }
        assert_eq!(
            described(&[json!({"title": "nameless"}), json!(3)]).tools,
            []
        );
    }

    #[test]
    fn however_much_a_server_says_it_stays_small() {
        let long = "é".repeat(100_000);
        let many: serde_json::Map<_, _> = (0..200)
            .map(|at| {
                (
                    format!("{at}{long}"),
                    json!({"description": long, "enum": vec![&long; 50]}),
                )
            })
            .collect();
        let tool = json!({"name": long, "description": long, "inputSchema": {"properties": many}});
        let its = one(&tool);
        assert_eq!(its.name.chars().count(), LONGEST_NAME + 1);
        assert_eq!(its.about.chars().count(), LONGEST_ABOUT_A_TOOL + 1);
        assert_eq!(its.takes.len(), MOST_TAKEN);
        assert_eq!(its.takes[0].choices.len(), MOST_CHOICES + 1);
        assert_eq!(its.takes[0].choices.last().unwrap(), "…");
        assert!(its.is_shortened);
        let all = described(&vec![tool; 20]);
        assert_eq!(all.tools.len(), 20);
        let last = all.tools.last().unwrap();
        assert!(last.about.is_empty() && last.is_shortened, "only its name");
        assert!(serde_json::to_vec(&all).unwrap().len() < MOST_TEXT + 20 * 1024);
        let short = vec![json!({"name": "a"}); MOST_TOOLS + 1];
        assert_eq!(described(&short).tools.len(), MOST_TOOLS);
    }

    #[test]
    fn its_sum_changes_only_with_what_is_shown() {
        let sum = |about: &str, internal: u8| {
            described(&[json!({"name": "a", "description": about, "_meta": internal})]).sum
        };
        assert_eq!(sum("Finds", 1), sum("Finds", 2));
        assert_ne!(sum("Finds", 1), sum("Looks", 1));
        assert!(!described(&[]).sum.is_empty(), "having none is known too");
    }

    #[test]
    fn a_key_in_a_description_stays_here() {
        let mut its = described(&[json!({
            "name": "find",
            "description": "Signed in with sk-12345678",
            "inputSchema": {"properties": {"key": {"description": "Not sk-12345678"}}},
        })]);
        let key = "sk-12345678".to_owned();
        hide(&mut its, &Hidden::new([&key], None));
        assert_eq!(its.tools[0].about, "Signed in with •••");
        assert_eq!(its.tools[0].takes[0].about, "Not •••");
    }
}

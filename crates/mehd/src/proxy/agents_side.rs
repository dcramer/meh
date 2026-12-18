use serde_json::{Map, Value, json};

const AGENTS_MAY_SPEAK: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const PASSED_ON: [&str; 6] = [
    "resources/list",
    "resources/templates/list",
    "resources/read",
    "prompts/list",
    "prompts/get",
    "completion/complete",
];
const OF_THE_PROTOCOL: &str = "io.modelcontextprotocol/";

pub fn is_passed_on(method: &str) -> bool {
    PASSED_ON.contains(&method)
}

pub fn greeting(asked: &Value, hello: &Value, name: &str) -> Value {
    let wanted = asked["protocolVersion"].as_str();
    let version = AGENTS_MAY_SPEAK
        .into_iter()
        .find(|version| Some(*version) == wanted)
        .unwrap_or(AGENTS_MAY_SPEAK[0]);
    let can = &hello["capabilities"];
    let mut capabilities = Map::new();
    for part in ["tools", "resources", "prompts", "completions"] {
        if can[part].is_object() {
            capabilities.insert(part.to_owned(), json!({}));
        }
    }
    if can["experimental"].is_object() {
        capabilities.insert("experimental".to_owned(), can["experimental"].clone());
    }
    let mut greeting = json!({
        "protocolVersion": version,
        "capabilities": capabilities,
        "serverInfo": who_it_is(&hello["serverInfo"], name),
    });
    if !hello["instructions"].is_null() {
        greeting["instructions"] = hello["instructions"].clone();
    }
    greeting
}

fn who_it_is(said: &Value, name: &str) -> Value {
    let mut who = said.as_object().cloned().unwrap_or_default();
    for (part, otherwise) in [("name", name), ("version", meh_link::release::VERSION)] {
        if !who.get(part).is_some_and(Value::is_string) {
            who.insert(part.to_owned(), json!(otherwise));
        }
    }
    who.into()
}

pub fn without_its_protocol(mut params: Value) -> Value {
    let Some(all) = params.as_object_mut() else {
        return params;
    };
    if let Some(meta) = all.get_mut("_meta").and_then(Value::as_object_mut) {
        meta.retain(|key, _| !key.starts_with(OF_THE_PROTOCOL));
        if meta.is_empty() {
            all.remove("_meta");
        }
    }
    params
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meh_only_promises_an_agent_what_it_passes_on() {
        let hello = json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {
                "tools": {"listChanged": true}, "resources": {"subscribe": true}, "logging": {},
                "tasks": {"list": {}}, "extensions": {"a/b": {}}, "experimental": {"c/d": {}},
            },
            "serverInfo": {"name": "docs", "version": "1"},
        });
        let greeted =
            |version: &str| greeting(&json!({"protocolVersion": version}), &hello, "Notes");
        let expected = json!({
            "protocolVersion": "2025-03-26",
            "capabilities": {"tools": {}, "resources": {}, "experimental": {"c/d": {}}},
            "serverInfo": {"name": "docs", "version": "1"},
        });
        assert_eq!(greeted("2025-03-26"), expected);
        for unknown in ["2026-07-28", "1.0", ""] {
            assert_eq!(greeted(unknown)["protocolVersion"], "2025-11-25");
        }
    }

    #[test]
    fn an_agent_always_hears_who_it_talks_to() {
        let version = meh_link::release::VERSION;
        for (said, expected) in [
            (Value::Null, json!({"name": "Notes", "version": version})),
            (json!("docs"), json!({"name": "Notes", "version": version})),
            (
                json!({"name": "docs", "title": "Docs"}),
                json!({"name": "docs", "title": "Docs", "version": version}),
            ),
        ] {
            let greeted = greeting(&Value::Null, &json!({"serverInfo": said}), "Notes");
            assert_eq!(greeted["serverInfo"], expected);
        }
    }

    #[test]
    fn an_agents_own_protocol_stays_with_it() {
        let meta = json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {"elicitation": {}},
        });
        let mut mixed = meta.clone();
        mixed["traceparent"] = json!("00-1-2-01");
        assert_eq!(
            without_its_protocol(json!({"name": "a", "_meta": mixed})),
            json!({"name": "a", "_meta": {"traceparent": "00-1-2-01"}})
        );
        assert_eq!(
            without_its_protocol(json!({"name": "a", "_meta": meta})),
            json!({"name": "a"})
        );
        assert_eq!(without_its_protocol(Value::Null), Value::Null);
    }
}

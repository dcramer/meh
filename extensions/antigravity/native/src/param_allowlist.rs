use meh_harness::param_allowlist::Rules;

pub const RULES: Rules = &[
    (
        "initialize",
        &["protocolVersion", "clientInfo", "clientCapabilities"],
    ),
    ("authenticate", &["methodId"]),
    (
        "session/new",
        &["cwd", "mcpServers", "additionalDirectories"],
    ),
    (
        "session/resume",
        &["sessionId", "cwd", "mcpServers", "additionalDirectories"],
    ),
    (
        "session/load",
        &["sessionId", "cwd", "mcpServers", "additionalDirectories"],
    ),
    (
        "session/set_config_option",
        &["sessionId", "configId", "value"],
    ),
    ("session/prompt", &["sessionId", "prompt"]),
    ("session/cancel", &["sessionId"]),
    ("session/close", &["sessionId"]),
];

#[cfg(test)]
mod tests {
    use super::*;
    use meh_harness::param_allowlist::unlisted;
    use serde_json::json;

    #[test]
    fn its_prompt_and_its_tools_stay_its_own() {
        let asked = json!({"_meta": {"antigravity": {"systemPrompt": {"append": "Be brief."}}}});
        let expected = "session/new with _meta".to_owned();
        assert_eq!(unlisted(RULES, "session/new", &asked), Some(expected));
        let asked = json!({"tools": [{"name": "user_ask"}]});
        let expected = "session/new with tools".to_owned();
        assert_eq!(unlisted(RULES, "session/new", &asked), Some(expected));
        let asked = json!({"mcpServers": [{"name": "meh"}]});
        assert_eq!(unlisted(RULES, "session/new", &asked), None);
    }
}

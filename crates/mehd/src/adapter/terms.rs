use serde_json::Value;

pub type Rules = &'static [(&'static str, &'static [&'static str])];

pub const CODEX: Rules = &[
    ("initialize", &["clientInfo", "capabilities"]),
    ("initialized", &[]),
    ("account/login/start", &["type", "apiKey"]),
    ("account/read", &[]),
    ("config/read", &["cwd", "includeLayers"]),
    ("hooks/list", &["cwds"]),
    ("model/list", &["cursor"]),
    ("skills/extraRoots/set", &["extraRoots"]),
    ("skills/list", &["cwds"]),
    (
        "thread/start",
        &[
            "cwd",
            "model",
            "approvalPolicy",
            "sandbox",
            "ephemeral",
            "config.mcp_servers",
        ],
    ),
    (
        "thread/resume",
        &[
            "threadId",
            "cwd",
            "model",
            "approvalPolicy",
            "sandbox",
            "config.mcp_servers",
        ],
    ),
    ("turn/start", &["threadId", "input", "model", "effort"]),
    ("turn/steer", &["threadId", "expectedTurnId", "input"]),
    ("turn/interrupt", &["threadId", "turnId"]),
];

pub const ANTIGRAVITY: Rules = &[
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

const CODEX_SETTINGS: [&str; 6] = [
    "hooks.PostToolUse",
    "hooks.state",
    "model_provider",
    "model_providers.chatgpt_plan",
    "model_catalog_json",
    "cli_auth_credentials_store",
];

pub fn unlisted(rules: Rules, method: &str, params: &Value) -> Option<String> {
    let Some((_, fields)) = rules.iter().find(|(name, _)| *name == method) else {
        return Some(method.to_owned());
    };
    let field = match params {
        Value::Null => None,
        params => beyond(fields, "", params),
    };
    field.map(|field| format!("{method} with {field}"))
}

fn beyond(fields: &[&str], within: &str, value: &Value) -> Option<String> {
    let Some(object) = value.as_object() else {
        return Some(within.trim_end_matches('.').to_owned());
    };
    object.iter().find_map(|(key, value)| {
        let path = format!("{within}{key}");
        if fields.contains(&path.as_str()) {
            return None;
        }
        let inside = format!("{path}.");
        if fields.iter().any(|field| field.starts_with(&inside)) {
            beyond(fields, &inside, value)
        } else {
            Some(path)
        }
    })
}

pub fn unlisted_setting(arguments: &[String]) -> Option<&str> {
    let is_listed = |pair: &&[String]| match pair {
        [flag, setting] => {
            let name = setting.split_once('=').map(|(name, _)| name);
            flag == "-c" && name.is_some_and(|name| CODEX_SETTINGS.contains(&name))
        }
        _ => false,
    };
    let pair = arguments.chunks(2).find(|pair| !is_listed(pair))?;
    pair.last().map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn no_way_to_change_a_prompt_gets_through() {
        for field in ["baseInstructions", "developerInstructions", "personality"] {
            for method in ["thread/start", "thread/resume"] {
                let asked = json!({"cwd": "/work", field: "Be brief."});
                let expected = format!("{method} with {field}");
                assert_eq!(unlisted(CODEX, method, &asked), Some(expected));
            }
        }
        for field in ["developer_instructions", "model_instructions_file"] {
            let asked = json!({"config": {"mcp_servers": {}, field: "Be brief."}});
            let expected = format!("thread/start with config.{field}");
            assert_eq!(unlisted(CODEX, "thread/start", &asked), Some(expected));
        }
        let asked = json!({"_meta": {"antigravity": {"systemPrompt": {"append": "Be brief."}}}});
        let expected = "session/new with _meta".to_owned();
        assert_eq!(unlisted(ANTIGRAVITY, "session/new", &asked), Some(expected));
    }

    #[test]
    fn tools_only_come_from_mcp_servers() {
        let asked = json!({"config": {"mcp_servers": {"meh": {"command": "meh"}}}});
        assert_eq!(unlisted(CODEX, "thread/start", &asked), None);
        let asked = json!({"dynamicTools": [{"name": "ask_user"}]});
        let expected = "thread/start with dynamicTools".to_owned();
        assert_eq!(unlisted(CODEX, "thread/start", &asked), Some(expected));
        let asked = json!({"mcpServers": [{"name": "meh"}]});
        assert_eq!(unlisted(ANTIGRAVITY, "session/new", &asked), None);
        let asked = json!({"tools": [{"name": "ask_user"}]});
        let expected = "session/new with tools".to_owned();
        assert_eq!(unlisted(ANTIGRAVITY, "session/new", &asked), Some(expected));
    }

    #[test]
    fn what_isnt_listed_is_refused_even_if_its_new() {
        let found = unlisted(CODEX, "thread/rewrite", &Value::Null);
        assert_eq!(found.as_deref(), Some("thread/rewrite"));
        let found = unlisted(CODEX, "turn/interrupt", &json!("t1"));
        assert_eq!(found.as_deref(), Some("turn/interrupt with "));
        let found = unlisted(CODEX, "thread/start", &json!({"config": "more"}));
        assert_eq!(found.as_deref(), Some("thread/start with config"));
    }

    #[test]
    fn what_a_person_says_and_their_servers_are_never_looked_into() {
        let said = json!([{"type": "text", "text": "developerInstructions"}]);
        let asked = json!({"threadId": "one", "input": said});
        assert_eq!(unlisted(CODEX, "turn/start", &asked), None);
        let asked = json!({"config": {"mcp_servers": {"systemPrompt": {"command": "meh"}}}});
        assert_eq!(unlisted(CODEX, "thread/start", &asked), None);
    }

    #[test]
    fn codex_starts_only_with_settings_on_the_list() {
        let arguments = |all: &[&str]| all.iter().map(|one| (*one).to_owned()).collect::<Vec<_>>();
        let fine = arguments(&[
            "-c",
            "model_provider=\"chatgpt_plan\"",
            "-c",
            "hooks.state={}",
        ]);
        assert_eq!(unlisted_setting(&fine), None);
        assert_eq!(unlisted_setting(&[]), None);
        for more in [
            ["-c", "developer_instructions=\"Be brief.\""],
            ["-c", "model_instructions_file=\"/tmp/mine\""],
            ["-c", "model_providers.other={}"],
            ["--enable", "hooks.state=1"],
        ] {
            let all = [fine.clone(), arguments(&more)].concat();
            assert_eq!(unlisted_setting(&all), Some(more[1]));
        }
        assert_eq!(
            unlisted_setting(&arguments(&["--search"])),
            Some("--search")
        );
    }
}

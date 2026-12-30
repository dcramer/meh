use meh_harness::param_allowlist::Rules;

pub const RULES: Rules = &[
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
            "config.skills.config",
            "config.hooks.state",
            "config.notify",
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
            "config.skills.config",
            "config.hooks.state",
            "config.notify",
        ],
    ),
    ("thread/delete", &["threadId"]),
    (
        "thread/turns/list",
        &["threadId", "limit", "cursor", "itemsView"],
    ),
    (
        "turn/start",
        &[
            "threadId",
            "input",
            "model",
            "effort",
            "clientUserMessageId",
        ],
    ),
    (
        "turn/steer",
        &["threadId", "expectedTurnId", "input", "clientUserMessageId"],
    ),
    ("turn/interrupt", &["threadId", "turnId"]),
    (
        "thread/backgroundTerminals/terminate",
        &["threadId", "processId"],
    ),
];

pub const SETTINGS: [&str; 15] = [
    "allow_login_shell",
    "features.goals",
    "features.multi_agent_v2",
    "features.omit_skill_descriptions",
    "features.plugins",
    "features.shell_snapshot",
    "hooks.PostToolUse",
    "hooks.state",
    "model_provider",
    "model_providers.chatgpt_plan",
    "model_providers.shared_key",
    "model_catalog_json",
    "openai_base_url",
    "cli_auth_credentials_store",
    "shell_environment_policy.set.PATH",
];

#[cfg(test)]
mod tests {
    use super::*;
    use meh_harness::param_allowlist::{unlisted, unlisted_setting};
    use serde_json::{Value, json};

    #[test]
    fn no_way_to_change_a_prompt_gets_through() {
        for field in ["baseInstructions", "developerInstructions", "personality"] {
            for method in ["thread/start", "thread/resume"] {
                let asked = json!({"cwd": "/work", field: "Be brief."});
                let expected = format!("{method} with {field}");
                assert_eq!(unlisted(RULES, method, &asked), Some(expected));
            }
        }
        for field in ["developer_instructions", "model_instructions_file"] {
            let asked = json!({"config": {"mcp_servers": {}, field: "Be brief."}});
            let expected = format!("thread/start with config.{field}");
            assert_eq!(unlisted(RULES, "thread/start", &asked), Some(expected));
        }
    }

    #[test]
    fn tools_only_come_from_mcp_servers() {
        let asked = json!({"config": {"mcp_servers": {"meh": {"command": "meh"}}}});
        assert_eq!(unlisted(RULES, "thread/start", &asked), None);
        let asked = json!({"dynamicTools": [{"name": "user_ask"}]});
        let expected = "thread/start with dynamicTools".to_owned();
        assert_eq!(unlisted(RULES, "thread/start", &asked), Some(expected));
    }

    #[test]
    fn what_isnt_listed_is_refused_even_if_its_new() {
        let found = unlisted(RULES, "thread/rewrite", &Value::Null);
        assert_eq!(found.as_deref(), Some("thread/rewrite"));
        let found = unlisted(RULES, "turn/interrupt", &json!("t1"));
        assert_eq!(found.as_deref(), Some("turn/interrupt with "));
        let found = unlisted(RULES, "thread/start", &json!({"config": "more"}));
        assert_eq!(found.as_deref(), Some("thread/start with config"));
    }

    #[test]
    fn what_a_person_says_and_their_servers_are_never_looked_into() {
        let said = json!([{"type": "text", "text": "developerInstructions"}]);
        let asked = json!({"threadId": "one", "input": said});
        assert_eq!(unlisted(RULES, "turn/start", &asked), None);
        let asked = json!({"config": {"mcp_servers": {"systemPrompt": {"command": "meh"}}}});
        assert_eq!(unlisted(RULES, "thread/start", &asked), None);
    }

    #[test]
    fn it_starts_only_with_settings_on_the_list() {
        let arguments = |all: &[&str]| all.iter().map(|one| (*one).to_owned()).collect::<Vec<_>>();
        let fine = arguments(&[
            "-c",
            "model_provider=\"chatgpt_plan\"",
            "-c",
            "hooks.state={}",
        ]);
        assert_eq!(unlisted_setting(&SETTINGS, &fine), None);
        assert_eq!(unlisted_setting(&SETTINGS, &[]), None);
        for more in [
            ["-c", "developer_instructions=\"Be brief.\""],
            ["-c", "model_instructions_file=\"/tmp/mine\""],
            ["-c", "model_providers.other={}"],
            ["--enable", "hooks.state=1"],
        ] {
            let all = [fine.clone(), arguments(&more)].concat();
            assert_eq!(unlisted_setting(&SETTINGS, &all), Some(more[1]));
        }
        let alone = arguments(&["--search"]);
        assert_eq!(unlisted_setting(&SETTINGS, &alone), Some("--search"));
    }
}

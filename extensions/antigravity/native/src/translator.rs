use meh_acp::{Translator, TranslatorConfig, static_mcp_tool_parser};
use meh_harness::Capabilities;
use meh_link::servers::{CONNECTORS, MEH, SPACES};
use std::path::PathBuf;

pub use meh_acp::SIGN_IN_NEEDED;

const MEHS_SERVERS: [&str; 3] = [CONNECTORS, SPACES, MEH];

pub const CAPABILITIES: Capabilities = Capabilities {
    steer: true,
    steers_at_once: true,
    names_threads: true,
    says_when_blocked: true,
};

pub fn translator(folder: impl Into<PathBuf>) -> Translator {
    Translator::new(
        folder,
        TranslatorConfig {
            agent_name: "Antigravity".to_owned(),
            mcp_tool_parser: static_mcp_tool_parser(of_mehs_servers),
            parse_pause_ms: Some(resets_in),
            hide_elicited_tool: Some("ask_question"),
            qualify_mcp_tool_name: false,
            raw_input_path_keys: &["Path"],
        },
    )
}

fn of_mehs_servers(name: &str) -> Option<(&'static str, &str)> {
    let name = name.strip_prefix("mcp_")?;
    MEHS_SERVERS.into_iter().find_map(|server| {
        let tool = name.strip_prefix(server)?.strip_prefix('_')?;
        Some((server, tool))
    })
}

fn resets_in(error: &str) -> Option<u64> {
    let (_, after) = error.split_once("Resets in ")?;
    let word = after
        .split_whitespace()
        .next()?
        .trim_end_matches(['.', ':', ',']);
    let mut seconds = 0;
    let mut digits = String::new();
    for letter in word.chars() {
        if letter.is_ascii_digit() {
            digits.push(letter);
            continue;
        }
        let length = match letter {
            'd' => 24 * 60 * 60,
            'h' => 60 * 60,
            'm' => 60,
            's' => 1,
            _ => return None,
        };
        let many = std::mem::take(&mut digits).parse::<u64>().ok()?;
        seconds = many.checked_mul(length)?.checked_add(seconds)?;
    }
    let is_a_time = digits.is_empty() && seconds > 0;
    is_a_time.then(|| seconds.checked_mul(1000))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_harness::{Output, rpc::RpcError};
    use meh_proto::event::{EventKind, Step, StepStatus, TurnEnd};
    use serde_json::{Value, json};

    const NOW: u64 = 1_797_400_000_000;

    fn events(outputs: Vec<Output>) -> Vec<EventKind> {
        outputs
            .into_iter()
            .filter_map(|output| match output {
                Output::Event(kind) => Some(kind),
                _ => None,
            })
            .collect()
    }

    fn step(outputs: Vec<Output>) -> Step {
        match events(outputs).pop() {
            Some(EventKind::Step(step)) => step,
            other => panic!("no step: {other:?}"),
        }
    }

    #[test]
    fn mehs_own_tools_arent_steps_and_other_servers_are() {
        let mut agent = translator("/work/api");
        let mut call = |input: Value, name: &str| {
            let call = json!({"sessionUpdate": "tool_call", "toolCallId": name, "title": name,
                "name": name, "kind": "other", "status": "pending", "rawInput": input});
            agent.update(&call, NOW)
        };
        let of = |server: &str| json!({"ServerName": server, "ToolName": "find"});
        assert!(call(of("meh"), "call_mcp_tool").is_empty());
        assert!(call(json!({}), "mcp_meh_user_ask").is_empty());
        assert!(call(json!({}), "ask_question").is_empty());
        let skill = json!({"ServerName": "meh", "ToolName": "skill_load"});
        assert_eq!(step(call(skill, "call_skill")).subject, "skill_load");
        for (name, subject) in [
            ("mcp_meh_skill_list", "skill_list"),
            ("mcp_meh_connectors_linear_find", "linear_find"),
            ("mcp_meh_spaces_space_update", "space_update"),
        ] {
            let found = step(call(json!({}), name));
            assert_eq!(found.subject, subject);
            assert_eq!(found.tool.as_deref(), Some(name));
        }
        assert_eq!(
            of_mehs_servers("mcp_meh_spaces_space_update"),
            Some((SPACES, "space_update"))
        );
        let external = step(call(of("linear"), "call_mcp"));
        assert_eq!(external.subject, "linear.find");
        assert_eq!(external.tool.as_deref(), Some("call_mcp"));
        let read_lowercase = json!({"sessionUpdate": "tool_call", "toolCallId": "r1",
            "title": "Read file", "kind": "read", "status": "completed",
            "rawInput": {"path": "/work/api/a.rs"}});
        assert_eq!(
            step(agent.update(&read_lowercase, NOW)).subject,
            "Read file"
        );
    }

    #[test]
    fn ask_question_hides_running_and_elicited_done_but_keeps_failed_and_legacy() {
        let mut agent = translator("/work/api");
        agent.mark_elicited("q_elicit");
        let elicited_done = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "q_elicit",
            "name": "ask_question",
            "title": "ask_question",
            "kind": "other",
            "status": "completed",
        });
        assert!(agent.update(&elicited_done, NOW).is_empty());
        let legacy_done = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "q_legacy",
            "name": "ask_question",
            "title": "ask_question",
            "kind": "other",
            "status": "completed",
            "rawOutput": {"output": "asked in chat"},
        });
        assert_eq!(
            step(agent.update(&legacy_done, NOW)).subject,
            "ask_question"
        );
        let failed = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "q_elicit",
            "name": "ask_question",
            "title": "ask_question",
            "kind": "other",
            "status": "failed",
            "rawOutput": {"error": "timed out"},
        });
        assert_eq!(step(agent.update(&failed, NOW)).status, StepStatus::Failed);

        let unfinished_legacy = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "q_unfinished_legacy",
            "name": "ask_question",
            "title": "ask_question",
            "kind": "other",
            "status": "in_progress",
        });
        let unfinished_elicited = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "q_unfinished_elicited",
            "name": "ask_question",
            "title": "ask_question",
            "kind": "other",
            "status": "in_progress",
        });
        assert!(agent.update(&unfinished_legacy, NOW).is_empty());
        assert!(agent.update(&unfinished_elicited, NOW).is_empty());
        agent.mark_elicited("q_unfinished_elicited");
        let left: Vec<Step> = events(agent.finish(false, NOW))
            .into_iter()
            .filter_map(|event| match event {
                EventKind::Step(step) => Some(step),
                _ => None,
            })
            .collect();
        assert_eq!(left.len(), 1, "{left:?}");
        assert_eq!(left[0].id, "q_unfinished_legacy");
        assert_eq!(left[0].status, StepStatus::Failed);
    }

    #[test]
    fn a_limit_with_a_reset_time_pauses_and_one_without_fails() {
        let end = |said: &str| {
            let error = RpcError::Refused(-32603, said.to_owned(), Value::Null);
            let mut agent = translator("/work/api");
            agent.reply(Err(error));
            events(agent.finish(false, NOW))
        };
        let quota = "RESOURCE_EXHAUSTED (code 429): Individual quota reached. Please upgrade your \
                     subscription to increase your limits. Resets in 47h1m5s.";
        let ended = end(quota);
        let until = NOW + (47 * 3600 + 65) * 1000;
        assert!(
            matches!(&ended[0], EventKind::Paused { until_ms, window, .. }
                if *until_ms == until && window == "usage"),
            "{ended:?}"
        );
        assert!(matches!(
            &ended[1],
            EventKind::TurnFinished {
                end: TurnEnd::Interrupted,
                ..
            }
        ));
        let empty = "Your organization's prepaid balance is insufficient.";
        assert!(matches!(
            &end(empty)[..],
            [EventKind::TurnFinished { end: TurnEnd::Failed { error }, .. }] if error == empty
        ));
        assert_eq!(resets_in("Resets in 36m46s."), Some((36 * 60 + 46) * 1000));
        assert_eq!(resets_in("Resets in a while"), None);
    }
}

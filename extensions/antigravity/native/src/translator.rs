use meh_acp::translator::UsageLayout;
use meh_acp::{McpToolParser, Translator, TranslatorConfig};
use meh_harness::Capabilities;
use meh_link::servers::parse_prefixed_tool;
use std::{path::PathBuf, sync::Arc};

pub use meh_acp::SIGN_IN_NEEDED;

pub const CAPABILITIES: Capabilities = Capabilities {
    steer: true,
    steers_at_once: true,
    names_threads: true,
    says_when_blocked: true,
};

pub fn translator(folder: impl Into<PathBuf>, servers: Vec<String>) -> Translator {
    Translator::new(
        folder,
        TranslatorConfig {
            agent_name: "Antigravity".to_owned(),
            mcp_tool_parser: mcp_tool_parser(servers),
            parse_pause_ms: Some(resets_in),
            parse_error_chunk: Some(error_in_chunk),
            hide_elicited_tool: Some("ask_question"),
            qualify_mcp_tool_name: false,
            raw_input_path_keys: &["Path"],
            initial_usage_layout: UsageLayout {
                thought_in_output: Some(true),
                cache_read_in_input: Some(false),
                ..UsageLayout::default()
            },
            usage_update_splits_message: true,
        },
    )
}

fn mcp_tool_parser(servers: Vec<String>) -> McpToolParser {
    Arc::new(move |name| {
        if let Some((server, tool)) = parse_prefixed_tool(name) {
            return Some((server.to_owned(), tool.to_owned()));
        }
        let name = name.strip_prefix("mcp_")?;
        servers.iter().find_map(|server| {
            let tool = name.strip_prefix(server.as_str())?.strip_prefix('_')?;
            (!tool.is_empty()).then(|| (server.clone(), tool.to_owned()))
        })
    })
}

fn error_in_chunk(text: &str) -> Option<&str> {
    text.strip_prefix("\n⚠ ")?.strip_suffix('\n')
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
    use meh_proto::content::Block;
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
        let servers = ["linear", "my_notes"].map(str::to_owned);
        let mut agent = translator("/work/api", servers.into());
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
            ("mcp_meh_artifacts_artifact_create", "artifact_create"),
        ] {
            let found = step(call(json!({}), name));
            assert_eq!(found.subject, subject);
            assert_eq!(found.tool.as_deref(), Some(name));
        }
        assert_eq!(
            parse_prefixed_tool("mcp_meh_spaces_space_update"),
            Some((meh_link::servers::SPACES, "space_update"))
        );
        assert_eq!(
            parse_prefixed_tool("mcp_meh_artifacts_artifact_create"),
            Some((meh_link::servers::ARTIFACTS, "artifact_create"))
        );
        for (name, subject) in [
            ("mcp_linear_find_issue", "linear.find_issue"),
            ("mcp_my_notes_find", "my_notes.find"),
            ("mcp_other_find", "mcp_other_find"),
        ] {
            assert_eq!(step(call(json!({}), name)).subject, subject);
        }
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
        let mut agent = translator("/work/api", vec![]);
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
            let mut agent = translator("/work/api", vec![]);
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

    #[test]
    fn an_error_written_as_the_last_text_ends_the_turn_like_a_refusal() {
        let chunk = |text: &str| {
            json!({"sessionUpdate": "agent_message_chunk", "messageId": "step-1",
                "content": {"type": "text", "text": text}})
        };
        let end = |texts: &[&str]| {
            let mut agent = translator("/work/api", vec![]);
            let mut outputs = vec![];
            for text in texts {
                outputs.extend(agent.update(&chunk(text), NOW));
            }
            agent.reply(Ok(json!({"stopReason": "end_turn"})));
            outputs.extend(agent.finish_message());
            outputs.extend(agent.finish(false, NOW));
            events(outputs)
        };
        let said = |event: &EventKind| match event {
            EventKind::AgentMessage { content, .. } => content.clone(),
            other => panic!("{other:?}"),
        };
        let quota = "\n⚠ Individual quota reached. Please upgrade your subscription to increase \
                     your limits. Resets in 35h6m38s.\n";
        let until = NOW + (35 * 3600 + 6 * 60 + 38) * 1000;

        let ended = end(&["Started both.", quota]);
        assert_eq!(said(&ended[0]), [Block::text("Started both.")]);
        assert!(
            matches!(&ended[1..], [
                EventKind::Paused { until_ms, auto_resume: true, .. },
                EventKind::TurnFinished { end: TurnEnd::Interrupted, .. },
            ] if *until_ms == until),
            "{ended:?}"
        );
        assert!(matches!(
            &end(&["\n⚠ API key not valid.\n"])[..],
            [EventKind::TurnFinished { end: TurnEnd::Failed { error }, .. }]
                if error == "API key not valid."
        ));

        let went_on = end(&[quota, "Going on."]);
        let text = format!("{}Going on.", quota.trim_start());
        assert_eq!(said(&went_on[0]), [Block::text(text)]);
        assert!(matches!(
            &went_on[1..],
            [EventKind::TurnFinished {
                end: TurnEnd::Finished,
                ..
            }]
        ));
    }

    #[test]
    fn first_cached_reply_keeps_cache_read_out_of_input() {
        let used = |usage: Value| {
            let mut agent = translator("/work/api", vec![]);
            agent.reply(Ok(json!({"stopReason": "end_turn", "usage": usage})));
            match events(agent.finish(false, NOW)).pop() {
                Some(EventKind::TurnFinished { end, usage, .. }) => {
                    assert_eq!(end, TurnEnd::Finished);
                    (
                        usage.all.input,
                        usage.all.output,
                        usage.all.cache_read,
                        usage.all.cache_write,
                    )
                }
                other => panic!("{other:?}"),
            }
        };
        let cached = json!({
            "inputTokens": 20000,
            "outputTokens": 100,
            "cachedReadTokens": 15000,
            "thoughtTokens": 80
        });
        assert_eq!(used(cached.clone()), (20000, 100, 15000, 0));
        let mut zero_total = cached.clone();
        zero_total["totalTokens"] = json!(0);
        assert_eq!(used(zero_total), (20000, 100, 15000, 0));
        let mut exact_total = cached;
        exact_total["totalTokens"] = json!(35100);
        assert_eq!(used(exact_total), (20000, 100, 15000, 0));
    }
}

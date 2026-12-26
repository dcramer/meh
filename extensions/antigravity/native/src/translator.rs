mod pace;

use meh_harness::{
    Capabilities, Output, rpc::RpcError, shown, shows_itself, thought::ThoughtLine, within,
};
use meh_link::servers::{CONNECTORS, MEH};
use meh_proto::{
    content::Block,
    event::{
        Blocked, EventKind, FileChange, Live, PlanItem, PlanStatus, Step, StepKind, StepStatus,
        TurnEnd, Usage,
    },
    id::MessageId,
};
use pace::Pace;
use serde_json::{Map, Value};
use std::{collections::HashMap, path::PathBuf};

const MEHS_SERVERS: [&str; 2] = [CONNECTORS, MEH];

pub const CAPABILITIES: Capabilities = Capabilities {
    steer: true,
    steers_at_once: true,
    names_threads: true,
    says_when_blocked: true,
};

fn of_mehs_servers(name: &str) -> Option<(&'static str, &str)> {
    let name = name.strip_prefix("mcp_")?;
    MEHS_SERVERS.into_iter().find_map(|server| {
        let tool = name.strip_prefix(server)?.strip_prefix('_')?;
        Some((server, tool))
    })
}

pub const SIGN_IN_NEEDED: i64 = -32000;

struct Said {
    by: Option<String>,
    id: MessageId,
    text: String,
}

pub struct Translator {
    folder: PathBuf,
    said: Option<Said>,
    thought: ThoughtLine,
    calls: HashMap<String, Map<String, Value>>,
    used: Usage,
    pace: Pace,
    end: Result<TurnEnd, RpcError>,
    was_blocked: bool,
}

impl Translator {
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
            said: None,
            thought: ThoughtLine::default(),
            calls: HashMap::new(),
            used: Usage::default(),
            pace: Pace::default(),
            end: Ok(TurnEnd::Finished),
            was_blocked: false,
        }
    }

    pub fn begins(&mut self, asked_ms: u64) {
        self.pace.begins(asked_ms);
    }

    pub fn update(&mut self, update: &Value, now_ms: u64) -> Vec<Output> {
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => {
                self.thought.clear();
                let mut outputs = told(self.pace.writes());
                outputs.extend(self.chunk(update, now_ms));
                outputs
            }
            Some("agent_thought_chunk") => {
                let mut outputs = told(self.pace.writes());
                outputs.extend(self.finish_message());
                let text = update["content"]["text"].as_str().unwrap_or_default();
                outputs.extend(self.thought.push(text));
                outputs
            }
            Some("tool_call" | "tool_call_update") => {
                self.thought.clear();
                let mut outputs = self.finish_message();
                outputs.extend(self.step(update, now_ms));
                outputs
            }
            Some("plan") => {
                let items = update["entries"].as_array().into_iter().flatten();
                let items = items.filter_map(plan_item).collect();
                vec![Output::Event(EventKind::Plan { items })]
            }
            Some("session_info_update") => update["title"]
                .as_str()
                .map(|said| Output::Title(said.to_owned()))
                .into_iter()
                .collect(),
            Some("usage_update") => {
                self.thought.clear();
                let mut outputs = self.finish_message();
                outputs.extend(told(self.pace.has_responded(now_ms)));
                outputs
            }
            _ => vec![],
        }
    }

    fn chunk(&mut self, update: &Value, now_ms: u64) -> Vec<Output> {
        let Some(text) = update["content"]["text"].as_str() else {
            return vec![];
        };
        let by = update["messageId"].as_str();
        let is_another = self
            .said
            .as_ref()
            .is_some_and(|said| by != said.by.as_deref());
        let mut outputs = if is_another {
            self.finish_message()
        } else {
            vec![]
        };
        let text = if self.said.is_none() {
            text.trim_start_matches(['\r', '\n'])
        } else {
            text
        };
        if text.is_empty() {
            return outputs;
        }
        let said = self.said.get_or_insert_with(|| Said {
            by: by.map(str::to_owned),
            id: MessageId::made_at(now_ms),
            text: String::new(),
        });
        said.text.push_str(text);
        outputs.push(Output::Live(Live::Text {
            message: said.id,
            append: text.to_owned(),
        }));
        outputs
    }

    pub fn finish_message(&mut self) -> Vec<Output> {
        let said = self.said.take().filter(|said| !said.text.trim().is_empty());
        let said = said.map(|Said { id, mut text, .. }| {
            text.truncate(text.trim_end_matches(['\r', '\n']).len());
            Output::Event(EventKind::AgentMessage {
                id,
                content: vec![Block::text(text)],
            })
        });
        said.into_iter().collect()
    }

    pub fn is_gone(&mut self, now_ms: u64) -> Vec<Output> {
        let mut outputs = self.finish_message();
        outputs.extend(told(self.pace.ends(true, now_ms)));
        outputs
    }

    pub fn reply(&mut self, reply: Result<Value, RpcError>) {
        let end = reply.map(|reply| {
            self.count(&reply);
            self.was_blocked |= reply["stopReason"] == "refusal";
            ended(reply["stopReason"].as_str())
        });
        if matches!(self.end, Ok(TurnEnd::Finished | TurnEnd::Interrupted)) {
            self.end = end;
        }
    }

    fn count(&mut self, reply: &Value) {
        let count = |key: &str| reply["usage"][key].as_u64().unwrap_or(0);
        let (input, output) = (count("inputTokens"), count("outputTokens"));
        let (cached, thought) = (count("cachedReadTokens"), count("thoughtTokens"));
        let beside_the_cache = Usage {
            input,
            output: output.saturating_add(thought),
            cache_read: cached,
            ..Usage::default()
        };
        let is_beside_the_cache = count("totalTokens") >= beside_the_cache.total();
        self.used.add(&Usage {
            input: if is_beside_the_cache {
                input
            } else {
                input.saturating_sub(cached)
            },
            ..beside_the_cache
        });
    }

    pub fn finish(&mut self, was_stopped: bool, now_ms: u64) -> Vec<Output> {
        self.thought.clear();
        let mut outputs = self.finish_message();
        outputs.extend(self.leave_calls());
        let end = std::mem::replace(&mut self.end, Ok(TurnEnd::Finished));
        let was_cut_off = was_stopped || end.is_err();
        outputs.extend(told(self.pace.ends(was_cut_off, now_ms)));
        if std::mem::take(&mut self.was_blocked) {
            outputs.push(Output::Event(EventKind::blocked(Blocked::default())));
        }
        let usage = std::mem::take(&mut self.used);
        let end = match end {
            _ if was_stopped => TurnEnd::Interrupted,
            Ok(end) => end,
            Err(RpcError::Refused(SIGN_IN_NEEDED, ..)) => {
                outputs.push(Output::SignedOut);
                TurnEnd::Interrupted
            }
            Err(error) => {
                let error = error.to_string();
                match resets_in(&error) {
                    Some(wait_ms) => {
                        outputs.push(Output::Event(EventKind::Paused {
                            window: "usage".to_owned(),
                            until_ms: now_ms.saturating_add(wait_ms),
                            auto_resume: true,
                            tries_again: false,
                            cut_off: None,
                        }));
                        TurnEnd::Interrupted
                    }
                    None => TurnEnd::Failed { error },
                }
            }
        };
        outputs.push(Output::Event(EventKind::turn_finished(end, usage)));
        outputs
    }

    fn leave_calls(&mut self) -> Vec<Output> {
        let calls = std::mem::take(&mut self.calls);
        let mut open: Vec<_> = calls
            .iter()
            .filter(|(_, call)| status(call) == StepStatus::Running)
            .collect();
        open.sort_by_key(|(id, _)| *id);
        let left = open.into_iter().filter_map(|(id, call)| {
            let mut step = self.read(id, call)?;
            step.status = StepStatus::Failed;
            Some(Output::Event(EventKind::Step(step)))
        });
        left.collect()
    }

    fn step(&mut self, update: &Value, now_ms: u64) -> Option<Output> {
        let id = update["toolCallId"].as_str()?;
        let known = self.calls.get(id);
        let is_named = ["title", "name"].iter().any(|key| update[*key].is_string());
        if known.is_none() && !is_named {
            return None;
        }
        let before = known.and_then(|call| self.read(id, call));
        let was = known.map(status);
        let mut call = known.cloned().unwrap_or_default();
        for (key, value) in update.as_object()? {
            if !value.is_null() {
                call.insert(key.clone(), value.clone());
            }
        }
        let is = status(&call);
        if was != Some(is) {
            self.pace.runs(id, is == StepStatus::Running, now_ms);
        }
        let after = self.read(id, &call);
        self.calls.insert(id.to_owned(), call);
        let after = after?;
        let is_news = before.is_none_or(|before| {
            (before.status, &before.subject) != (after.status, &after.subject)
        });
        is_news.then_some(Output::Event(EventKind::Step(after)))
    }

    fn read(&self, id: &str, call: &Map<String, Value>) -> Option<Step> {
        let text = |key: &str| call.get(key).and_then(Value::as_str).unwrap_or_default();
        let input = |keys: &[&str]| {
            let input = call.get("rawInput")?;
            keys.iter().find_map(|key| input[*key].as_str())
        };
        let (kind, name, title) = (text("kind"), text("name"), text("title"));
        let called = input(&["ServerName"]).map(|server| {
            let tool = input(&["ToolName"]).unwrap_or(title);
            (server, tool)
        });
        let from = called.or_else(|| [name, title].into_iter().find_map(of_mehs_servers));
        if from.is_some_and(|(server, tool)| shows_itself(server, tool)) {
            return None;
        }
        let places = call.get("locations").and_then(Value::as_array);
        let places = places.into_iter().flatten();
        let mut places: Vec<_> = places
            .filter_map(|place| Some(self.relative(place["path"].as_str()?)))
            .collect();
        places.dedup();
        if places.is_empty() {
            places.extend(input(&["Path"]).map(|path| self.relative(path)));
        }
        let place = places.join(", ");
        let files = self.files(call);
        let named = |usual: &str| {
            if usual.is_empty() {
                title.to_owned()
            } else {
                usual.to_owned()
            }
        };
        let (kind, subject) = match (kind, from) {
            (_, Some((server, tool))) => (StepKind::Other, shown(server, tool)),
            ("execute", _) => {
                let command = input(&["CommandLine", "command"]);
                (StepKind::Run, named(command.unwrap_or_default()))
            }
            ("edit" | "delete" | "move", _) => {
                let changed: Vec<_> = files.iter().map(|file| file.path.as_str()).collect();
                let changed = if changed.is_empty() {
                    place
                } else {
                    changed.join(", ")
                };
                (StepKind::Edit, named(&changed))
            }
            ("read", _) => (StepKind::Read, named(&place)),
            ("search" | "fetch", _) => (StepKind::Search, title.to_owned()),
            _ => {
                let other = title
                    .strip_prefix("Run ")
                    .filter(|rest| !name.is_empty() && *rest == name)
                    .or((!title.is_empty()).then_some(title))
                    .unwrap_or(name);
                (StepKind::Other, other.to_owned())
            }
        };
        Some(Step {
            id: id.to_owned(),
            kind,
            subject,
            status: status(call),
            files,
            result: result(call),
            helper: None,
            tool: Some(if name.is_empty() { text("kind") } else { name }.to_owned()),
            brief: None,
            about: None,
        })
    }

    fn files(&self, call: &Map<String, Value>) -> Vec<FileChange> {
        let mut files: Vec<FileChange> = vec![];
        for diff in content(call).filter(|item| item["type"] == "diff") {
            let Some(path) = diff["path"].as_str() else {
                continue;
            };
            let path = self.relative(path);
            let text = |key: &str| diff[key].as_str().unwrap_or_default();
            let (added, removed) = changed_lines(text("oldText"), text("newText"));
            match files.iter_mut().find(|file| file.path == path) {
                Some(file) => {
                    file.added += added;
                    file.removed += removed;
                }
                None => files.push(FileChange {
                    path,
                    added,
                    removed,
                }),
            }
        }
        files
    }

    fn relative(&self, path: &str) -> String {
        within(&self.folder, path)
    }
}

fn told(kinds: impl IntoIterator<Item = EventKind>) -> Vec<Output> {
    kinds.into_iter().map(Output::Event).collect()
}

fn plan_item(entry: &Value) -> Option<PlanItem> {
    Some(PlanItem {
        text: entry["content"].as_str()?.to_owned(),
        status: match entry["status"].as_str() {
            Some("completed") => PlanStatus::Done,
            Some("in_progress") => PlanStatus::Doing,
            _ => PlanStatus::Pending,
        },
    })
}

fn status(call: &Map<String, Value>) -> StepStatus {
    match call.get("status").and_then(Value::as_str) {
        Some("completed") => StepStatus::Done,
        Some("failed") => StepStatus::Failed,
        _ => StepStatus::Running,
    }
}

fn content(call: &Map<String, Value>) -> impl Iterator<Item = &Value> {
    let content = call.get("content").and_then(Value::as_array);
    content.into_iter().flatten()
}

fn result(call: &Map<String, Value>) -> Vec<Block> {
    let shown = content(call).filter(|item| item["type"] == "content");
    let shown: Vec<_> = shown
        .filter_map(|item| Block::from_mcp(&item["content"]))
        .collect();
    if !shown.is_empty() {
        return shown;
    }
    let raw = call
        .get("rawOutput")
        .and_then(|raw| raw.as_str().or_else(|| raw["output"].as_str()));
    let raw = raw.filter(|text| !text.is_empty());
    raw.map(Block::text).into_iter().collect()
}

fn ended(reason: Option<&str>) -> TurnEnd {
    let failed = |error: &str| TurnEnd::Failed {
        error: error.to_owned(),
    };
    match reason {
        Some("cancelled") => TurnEnd::Interrupted,
        Some("refusal") => failed("The model refused to go on"),
        Some("max_tokens") => failed("The model wrote as much as it can in one go"),
        Some("max_turn_requests") => failed("Antigravity hit its step limit for one turn"),
        _ => TurnEnd::Finished,
    }
}

fn changed_lines(before: &str, after: &str) -> (u32, u32) {
    let (before, after): (Vec<_>, Vec<_>) = (before.lines().collect(), after.lines().collect());
    let same_start = before
        .iter()
        .zip(&after)
        .take_while(|(a, b)| a == b)
        .count();
    let (before, after) = (&before[same_start..], &after[same_start..]);
    let ends = before.iter().rev().zip(after.iter().rev());
    let same_end = ends.take_while(|(a, b)| a == b).count();
    let count = |lines: usize| (lines - same_end) as u32;
    (count(after.len()), count(before.len()))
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
    use meh_harness::odd;
    use meh_proto::event::Response;
    use rand::RngExt;
    use serde_json::json;

    const NOW: u64 = 1_797_400_000_000;

    fn translator() -> Translator {
        Translator::new("/work/api")
    }

    fn events(outputs: Vec<Output>) -> Vec<EventKind> {
        let event = |output| match output {
            Output::Event(kind) => Some(kind),
            _ => None,
        };
        outputs.into_iter().filter_map(event).collect()
    }

    fn step(outputs: Vec<Output>) -> Step {
        match events(outputs).pop() {
            Some(EventKind::Step(step)) => step,
            other => panic!("no step: {other:?}"),
        }
    }

    fn chunk(text: &str, message: Option<&str>) -> Value {
        json!({"sessionUpdate": "agent_message_chunk", "messageId": message,
            "content": {"type": "text", "text": text}})
    }

    #[test]
    fn a_message_ends_where_something_else_begins() {
        let mut agent = translator();
        let texts = |outputs: Vec<Output>| -> Vec<String> {
            let text = |kind| match kind {
                EventKind::AgentMessage { content, .. } => match &content[..] {
                    [Block::Text { text }] => text.clone(),
                    other => panic!("{other:?}"),
                },
                other => panic!("{other:?}"),
            };
            events(outputs).into_iter().map(text).collect()
        };
        assert!(texts(agent.update(&chunk("I'll ", None), NOW)).is_empty());
        assert!(texts(agent.update(&chunk("look.", None), NOW)).is_empty());
        let thought = json!({"sessionUpdate": "agent_thought_chunk", "content": {}});
        assert_eq!(texts(agent.update(&thought, NOW)), ["I'll look."]);
        agent.update(&chunk("One.", Some("a")), NOW);
        let next = agent.update(&chunk("\n\n", Some("b")), NOW);
        assert_eq!(texts(next), ["One."]);
        agent.update(&chunk("Two.", Some("b")), NOW);
        let usage = json!({"sessionUpdate": "usage_update", "used": 1, "size": 2});
        assert_eq!(texts(agent.update(&usage, NOW)), ["Two."]);
        assert!(agent.update(&usage, NOW).is_empty());
    }

    #[test]
    fn a_response_ends_where_its_calls_begin_and_has_no_tokens_of_its_own() {
        let mut agent = translator();
        agent.begins(NOW);
        let call = |id: &str, status: &str| {
            json!({"sessionUpdate": "tool_call", "toolCallId": id, "kind": "read",
                "title": "Read it", "status": status})
        };
        let usage = json!({"sessionUpdate": "usage_update", "used": 1, "size": 2});
        let mut said = vec![];
        for (at_ms, update) in [
            (500, chunk("Looking.", None)),
            (600, call("1", "in_progress")),
            (620, call("1", "completed")),
            (650, call("2", "in_progress")),
            (670, call("2", "completed")),
            (671, usage),
        ] {
            said.extend(events(agent.update(&update, NOW + at_ms)));
        }
        let responded = Response {
            began_ms: NOW,
            ended_ms: NOW + 600,
            ..Response::default()
        };
        assert_eq!(said.last(), Some(&EventKind::Responded(responded)));
        let all = said
            .iter()
            .filter(|kind| matches!(kind, EventKind::Responded(_)));
        assert_eq!(all.count(), 1);
    }

    #[test]
    fn only_newlines_at_the_edges_of_a_message_are_trimmed() {
        let mut agent = translator();
        assert!(agent.update(&chunk("\n\n", None), NOW).is_empty());
        let first = agent.update(&chunk("\n\n    code", None), NOW);
        let [Output::Live(Live::Text { message, append })] = first.as_slice() else {
            panic!("{first:?}")
        };
        assert_eq!(append, "    code");
        for text in ["\n\n", "More.  \nNext.\r\n"] {
            assert_eq!(
                agent.update(&chunk(text, None), NOW),
                [Output::Live(Live::Text {
                    message: *message,
                    append: text.to_owned(),
                })]
            );
        }
        let usage = json!({"sessionUpdate": "usage_update"});
        assert_eq!(
            agent.update(&usage, NOW),
            [Output::Event(EventKind::AgentMessage {
                id: *message,
                content: vec![Block::text("    code\n\nMore.  \nNext.")],
            })]
        );
    }

    #[test]
    fn thought_chunks_emit_a_live_summary_when_ready() {
        let mut agent = translator();
        let thought = |text: &str| json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": text}});
        assert_eq!(
            agent.update(&thought("Checking "), NOW),
            [Output::Live(Live::Thinking { summary: None })]
        );
        assert_eq!(
            agent.update(&thought("the layout. Next step."), NOW),
            [Output::Live(Live::Thinking {
                summary: Some("Checking the layout.".into()),
            })]
        );
        assert_eq!(agent.update(&thought(" Still going."), NOW), []);
    }

    #[test]
    fn session_info_names_the_thread() {
        let mut agent = translator();
        let info = json!({"sessionUpdate": "session_info_update", "title": "Fix the race"});
        assert_eq!(
            agent.update(&info, NOW),
            [Output::Title("Fix the race".to_owned())]
        );
    }

    #[test]
    fn a_command_is_one_step_from_start_to_end() {
        let mut agent = translator();
        let begun = json!({"sessionUpdate": "tool_call", "toolCallId": "1", "title": "Run tests",
            "kind": "execute", "status": "pending", "rawInput": {"CommandLine": "cargo test"}});
        let begun = step(agent.update(&begun, NOW));
        assert_eq!(begun.kind, StepKind::Run);
        assert_eq!(begun.subject, "cargo test");
        assert_eq!(begun.status, StepStatus::Running);
        let working = json!({"sessionUpdate": "tool_call_update", "toolCallId": "1",
            "status": "in_progress", "title": null});
        assert!(agent.update(&working, NOW).is_empty());
        let done = json!({"sessionUpdate": "tool_call_update", "toolCallId": "1",
            "status": "completed",
            "content": [{"type": "content", "content": {"type": "text", "text": "ok"}}]});
        let done = step(agent.update(&done, NOW));
        assert_eq!(done.subject, "cargo test");
        assert_eq!(done.status, StepStatus::Done);
        assert_eq!(done.result, [Block::text("ok")]);
    }

    #[test]
    fn other_tools_drop_run_prefix_and_read_object_raw_output() {
        let mut agent = translator();
        let call = json!({"sessionUpdate": "tool_call", "toolCallId": "1",
            "name": "send_message", "title": "Run send_message", "kind": "other",
            "status": "completed", "rawOutput": {"output": "sent", "exit_code": 0}});
        let done = step(agent.update(&call, NOW));
        assert_eq!(done.kind, StepKind::Other);
        assert_eq!(done.subject, "send_message");
        assert_eq!(done.result, [Block::text("sent")]);
    }

    #[test]
    fn an_edit_says_what_changed_in_each_file() {
        let mut agent = translator();
        let hunk = |old: Value, new: &str| json!({"type": "diff", "path": "/work/api/src/a.rs", "oldText": old, "newText": new});
        let edit = json!({"sessionUpdate": "tool_call", "toolCallId": "1", "title": "Edit a.rs",
        "kind": "edit", "status": "completed", "content": [
            hunk("one\ntwo\nthree\n".into(), "one\n2\n2.5\nthree\n"),
            hunk(Value::Null, "last\n"),
        ]});
        let edit = step(agent.update(&edit, NOW));
        assert_eq!(edit.subject, "src/a.rs");
        let [file] = &edit.files[..] else {
            panic!("{:?}", edit.files)
        };
        assert_eq!((file.added, file.removed), (3, 1));
    }

    #[test]
    fn mehs_own_tools_arent_steps_and_other_servers_are() {
        let mut agent = translator();
        let mut call = |input: Value, name: &str| {
            let call = json!({"sessionUpdate": "tool_call", "toolCallId": name, "title": name,
                "name": name, "kind": "other", "status": "pending", "rawInput": input});
            agent.update(&call, NOW)
        };
        let of = |server: &str| json!({"ServerName": server, "ToolName": "find"});
        assert!(call(of("meh"), "call_mcp_tool").is_empty());
        assert!(call(json!({}), "mcp_meh_user_ask").is_empty());
        let skill = json!({"ServerName": "meh", "ToolName": "skill_load"});
        assert_eq!(step(call(skill, "call_skill")).subject, "skill_load");
        for (name, subject) in [
            ("mcp_meh_skill_list", "skill_list"),
            ("mcp_meh_connectors_linear_find", "linear_find"),
        ] {
            assert_eq!(step(call(json!({}), name)).subject, subject);
        }
        assert_eq!(step(call(of("linear"), "call_mcp")).subject, "linear.find");
    }

    #[test]
    fn tokens_are_counted_once_whichever_way_the_cache_is_told() {
        let used = |total: u64| {
            let mut agent = translator();
            let usage = json!({"inputTokens": 100, "outputTokens": 20, "thoughtTokens": 5,
                "cachedReadTokens": 60, "totalTokens": total});
            agent.reply(Ok(json!({"stopReason": "end_turn", "usage": usage})));
            let last = events(agent.finish(false, NOW));
            match last.last() {
                Some(EventKind::TurnFinished { end, usage, .. }) => {
                    assert_eq!(*end, TurnEnd::Finished);
                    (usage.all.input, usage.all.output, usage.all.cache_read)
                }
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(used(125), (40, 25, 60));
        assert_eq!(used(185), (100, 25, 60));
    }

    #[test]
    fn a_refusal_survives_later_replies_but_only_in_its_turn() {
        let mut agent = translator();
        for (reason, expected) in [
            (
                "refusal",
                TurnEnd::Failed {
                    error: "The model refused to go on".into(),
                },
            ),
            ("cancelled", TurnEnd::Finished),
        ] {
            agent.reply(Ok(json!({"stopReason": reason})));
            agent.reply(Ok(
                json!({"stopReason": "end_turn", "usage": {"inputTokens": 7}}),
            ));
            let mut told = events(agent.finish(false, NOW));
            assert!(matches!(
                told.pop(),
                Some(EventKind::TurnFinished { end, usage, .. }) if end == expected && usage.all.input == 7
            ));
            let blocked = (reason == "refusal").then(|| EventKind::Blocked(Blocked::default()));
            assert_eq!(told, Vec::from_iter(blocked));
        }
    }

    #[test]
    fn a_limit_with_a_reset_time_pauses_and_one_without_fails() {
        let end = |said: &str| {
            let error = RpcError::Refused(-32603, said.to_owned(), Value::Null);
            let mut agent = translator();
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
    fn a_lost_sign_in_asks_for_one_instead_of_failing() {
        let error = RpcError::Refused(
            SIGN_IN_NEEDED,
            "Authentication required".into(),
            Value::Null,
        );
        let mut agent = translator();
        agent.reply(Err(error));
        let outputs = agent.finish(false, NOW);
        assert_eq!(outputs[0], Output::SignedOut);
        assert!(matches!(
            &outputs[1],
            Output::Event(EventKind::TurnFinished {
                end: TurnEnd::Interrupted,
                ..
            })
        ));
    }

    #[test]
    fn stopping_leaves_no_step_running() {
        let mut agent = translator();
        let call = json!({"sessionUpdate": "tool_call", "toolCallId": "1", "title": "x",
            "kind": "execute", "status": "in_progress", "rawInput": {"CommandLine": "sleep 9"}});
        agent.update(&call, NOW);
        agent.reply(Ok(json!({"stopReason": "cancelled"})));
        let ended = events(agent.finish(true, NOW));
        assert!(matches!(&ended[0], EventKind::Step(step) if step.status == StepStatus::Failed));
        assert_eq!(ended.len(), 2);
    }

    #[test]
    fn whatever_antigravity_says_it_can_be_passed_on() {
        let call = |id: &str, more: Value| {
            let mut call = json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": "Do it",
                "status": "in_progress", "rawInput": {"CommandLine": "ls", "Path": "/work/api"}});
            call.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            call
        };
        let usual = [
            chunk("Hello", None),
            chunk("Hello", Some("m")),
            json!({"sessionUpdate": "agent_thought_chunk", "content": {}}),
            json!({"sessionUpdate": "usage_update"}),
            json!({"sessionUpdate": "session_info_update", "title": "Paint the shed"}),
            json!({"sessionUpdate": "plan", "entries": [{"content": "One", "status": "pending"}]}),
            call("a", json!({"kind": "execute"})),
            call(
                "b",
                json!({"kind": "read", "locations": [{"path": "/work/api/a"}]}),
            ),
            call(
                "c",
                json!({"rawInput": {"ServerName": "acme", "ToolName": "ship"}}),
            ),
            call(
                "d",
                json!({"kind": "edit", "content": [{"type": "diff", "path": "/work/api/a",
                "oldText": "a\nb", "newText": "a\nc"}]}),
            ),
            call(
                "a",
                json!({"sessionUpdate": "tool_call_update", "status": "completed",
                "rawOutput": {"output": "ok"}}),
            ),
            call(
                "d",
                json!({"sessionUpdate": "tool_call_update", "status": "failed"}),
            ),
        ];
        let replies = [
            json!({"stopReason": "end_turn", "usage": {"inputTokens": 9, "outputTokens": 2,
                "cachedReadTokens": 3, "thoughtTokens": 1, "totalTokens": 15}}),
            json!({"error": "Resets in 1d2h3m."}),
        ];
        for seed in odd::SEEDS {
            let mut dice = odd::dice(seed);
            let mut agent = translator();
            for update in odd::conversation(&usual, &mut dice) {
                odd::can_be_passed_on(&agent.update(&update, NOW));
                if dice.random_bool(0.8) {
                    continue;
                }
                let reply = odd::conversation(&replies, &mut dice).swap_remove(0);
                let reply = match reply["error"].as_str() {
                    Some(why) => Err(RpcError::Refused(1, why.to_owned(), Value::Null)),
                    None => Ok(reply),
                };
                agent.reply(reply);
                odd::can_be_passed_on(&agent.finish(false, NOW));
            }
        }
    }

    #[test]
    fn news_of_a_call_nobody_heard_begin_is_no_step() {
        let mut agent = translator();
        let late = json!({"sessionUpdate": "tool_call_update", "toolCallId": "a",
            "status": "failed"});
        assert_eq!(agent.update(&late, NOW), []);
    }
}

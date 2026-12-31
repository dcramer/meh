use agent_client_protocol_schema::v2::{
    ContentBlock, Diff, DiffChange, TextContent, ToolCallContent, ToolCallStatus, ToolCallUpdate,
    ToolKind,
};
use meh_acp::McpToolParser;
use meh_acp_client::content::to_acp;
use meh_acp_extensions::{McpTool, MetaExtension};
use meh_harness::{shown, shows_itself, within};
use meh_proto::content::Block;
use serde_json::{Map, Value};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

pub struct ToolNames {
    pub parse_mcp_tool: McpToolParser,
    pub hidden_when_elicited: Option<&'static str>,
    pub qualifies_mcp_tools: bool,
    pub path_keys: &'static [&'static str],
}

type Fields = Map<String, Value>;

pub struct ToolCalls {
    folder: PathBuf,
    names: ToolNames,
    calls: HashMap<String, Fields>,
    elicited: HashSet<String>,
}

pub struct Changed {
    pub is_running: Option<bool>,
    pub update: Option<ToolCallUpdate>,
}

struct Described {
    kind: ToolKind,
    title: String,
    name: String,
    mcp: Option<(McpTool, Option<Value>)>,
}

impl ToolCalls {
    pub fn new(folder: PathBuf, names: ToolNames) -> Self {
        Self {
            folder,
            names,
            calls: HashMap::new(),
            elicited: HashSet::new(),
        }
    }

    pub fn elicits(&mut self, id: &str) {
        self.elicited.insert(id.to_owned());
    }

    pub fn update(&mut self, id: &str, update: &Value) -> Option<Changed> {
        let known = self.calls.get(id);
        let is_named = ["title", "name"].iter().any(|key| update[*key].is_string());
        if known.is_none() && !is_named {
            return None;
        }
        let told = |call: &Fields| {
            let status = status(call);
            let described = self.describe(id, call, &status)?;
            Some((status, described))
        };
        let before = known.and_then(told);
        let was = known.map(status);
        let mut call = known.cloned().unwrap_or_default();
        let news = update.as_object()?.iter();
        call.extend(
            news.filter(|(_, value)| !value.is_null())
                .map(|(key, value)| (key.clone(), value.clone())),
        );
        let is = status(&call);
        let after = told(&call).filter(|(is, after)| {
            before
                .as_ref()
                .is_none_or(|(was, before)| was != is || before.title != after.title)
        });
        let changed = Changed {
            is_running: (was.as_ref() != Some(&is)).then_some(is == ToolCallStatus::InProgress),
            update: after.map(|(status, its)| self.to_update(id, &call, status, its)),
        };
        self.calls.insert(id.to_owned(), call);
        Some(changed)
    }

    pub fn fail_unfinished(&mut self) -> Vec<ToolCallUpdate> {
        let mut unfinished: Vec<_> = self.calls.iter().collect();
        unfinished.retain(|(_, call)| status(call) == ToolCallStatus::InProgress);
        unfinished.retain(|(id, call)| !self.is_elicited(id, text(call, "name")));
        unfinished.sort_by_key(|(id, _)| *id);
        let failed = unfinished.into_iter().filter_map(|(id, call)| {
            let its = self.describe(id, call, &ToolCallStatus::Failed)?;
            Some(self.to_update(id, call, ToolCallStatus::Failed, its))
        });
        let failed = failed.collect();
        self.calls.clear();
        self.elicited.clear();
        failed
    }

    fn is_elicited(&self, id: &str, name: &str) -> bool {
        self.names.hidden_when_elicited == Some(name) && self.elicited.contains(id)
    }

    fn describe(&self, id: &str, call: &Fields, status: &ToolCallStatus) -> Option<Described> {
        let (kind, name, title) = (text(call, "kind"), text(call, "name"), text(call, "title"));
        let is_hidden = match status {
            ToolCallStatus::InProgress => self.names.hidden_when_elicited == Some(name),
            ToolCallStatus::Completed => self.is_elicited(id, name),
            _ => false,
        };
        if is_hidden {
            return None;
        }
        if let Some((tool, input)) = self.mcp_tool(call) {
            if shows_itself(&tool.server, &tool.tool) {
                return None;
            }
            let name = match self.names.qualifies_mcp_tools {
                true => format!("{}.{}", tool.server, tool.tool),
                false => name_or_kind(name, kind),
            };
            return Some(Described {
                kind: ToolKind::Other,
                title: shown(&tool.server, &tool.tool),
                name,
                mcp: Some((tool, input)),
            });
        }
        let or_title = |text: String| match text.is_empty() {
            true => title.to_owned(),
            false => text,
        };
        let title = match kind {
            "execute" => {
                let command = input(call, &["CommandLine", "command"]);
                or_title(command.unwrap_or_default().to_owned())
            }
            "edit" | "delete" | "move" => or_title(match self.changed_paths(call) {
                paths if paths.is_empty() => self.places(call),
                paths => paths.join(", "),
            }),
            "read" => or_title(self.places(call)),
            "search" | "fetch" => title.to_owned(),
            _ => {
                let is_name = |rest: &&str| !name.is_empty() && *rest == name;
                let bare = title.strip_prefix("Run ").filter(is_name);
                let named = bare.or((!title.is_empty()).then_some(title));
                named.unwrap_or(name).to_owned()
            }
        };
        Some(Described {
            kind: tool_kind(kind),
            title,
            name: name_or_kind(name, kind),
            mcp: None,
        })
    }

    fn mcp_tool(&self, call: &Fields) -> Option<(McpTool, Option<Value>)> {
        let title = text(call, "title");
        let raw = call.get("rawInput");
        if let Some(server) = input(call, &["ServerName"]) {
            let tool = McpTool {
                server: server.to_owned(),
                tool: input(call, &["ToolName"]).unwrap_or(title).to_owned(),
            };
            let arguments = raw.and_then(|raw| raw.get("Arguments"));
            return Some((tool, arguments.cloned()));
        }
        let mut names = [text(call, "name"), title].into_iter();
        let (server, tool) = names.find_map(|name| (self.names.parse_mcp_tool)(name))?;
        Some((McpTool { server, tool }, raw.cloned()))
    }

    fn places(&self, call: &Fields) -> String {
        let places = call.get("locations").and_then(Value::as_array);
        let places = places.into_iter().flatten();
        let places = places.filter_map(|place| place["path"].as_str());
        let mut places: Vec<_> = places.map(|path| self.relative(path)).collect();
        places.dedup();
        if places.is_empty() {
            places.extend(input(call, self.names.path_keys).map(|path| self.relative(path)));
        }
        places.join(", ")
    }

    fn changed_paths(&self, call: &Fields) -> Vec<String> {
        let mut paths = vec![];
        for diff in content(call, "diff") {
            let path = diff["path"].as_str().map(|path| self.relative(path));
            paths.extend(path.filter(|path| !paths.contains(path)));
        }
        paths
    }

    fn relative(&self, path: &str) -> String {
        within(&self.folder, path)
    }

    fn to_update(
        &self,
        id: &str,
        call: &Fields,
        status: ToolCallStatus,
        its: Described,
    ) -> ToolCallUpdate {
        let mut content = self.diffs(call);
        content.extend(result(call).iter().filter_map(to_acp).map(Into::into));
        let update = ToolCallUpdate::new(id.to_owned())
            .name(its.name)
            .title(its.title)
            .kind(its.kind)
            .status(status)
            .content(content);
        match its.mcp {
            Some((tool, Some(input))) => update.raw_input(input).meta(tool.to_meta()),
            Some((tool, None)) => update.meta(tool.to_meta()),
            None => update,
        }
    }

    fn diffs(&self, call: &Fields) -> Vec<ToolCallContent> {
        let diffs: Vec<_> = content(call, "diff").collect();
        let of = |path: &String| {
            let is_its = |diff: &&&Value| {
                let its = diff["path"].as_str();
                its.is_some_and(|its| self.relative(its) == *path)
            };
            let its: Vec<_> = diffs.iter().filter(is_its).copied().collect();
            let absolute = self
                .folder
                .join(its[0]["path"].as_str().unwrap_or_default());
            let change = match its.iter().all(|diff| diff["oldText"].is_null()) {
                true => DiffChange::add(absolute),
                false => DiffChange::modify(absolute),
            };
            Diff::patch(git_patch(path, &its), vec![change]).into()
        };
        self.changed_paths(call).iter().map(of).collect()
    }
}

fn text<'a>(call: &'a Fields, key: &str) -> &'a str {
    call.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn input<'a>(call: &'a Fields, keys: &[&str]) -> Option<&'a str> {
    let input = call.get("rawInput")?;
    keys.iter().find_map(|key| input[*key].as_str())
}

fn content<'a>(call: &'a Fields, kind: &'static str) -> impl Iterator<Item = &'a Value> {
    let content = call.get("content").and_then(Value::as_array);
    let content = content.into_iter().flatten();
    content.filter(move |item| item["type"] == kind)
}

fn status(call: &Fields) -> ToolCallStatus {
    match text(call, "status") {
        "completed" => ToolCallStatus::Completed,
        "failed" => ToolCallStatus::Failed,
        _ => ToolCallStatus::InProgress,
    }
}

fn name_or_kind(name: &str, kind: &str) -> String {
    match name.is_empty() {
        true => kind.to_owned(),
        false => name.to_owned(),
    }
}

fn tool_kind(kind: &str) -> ToolKind {
    match kind {
        "read" => ToolKind::Read,
        "edit" => ToolKind::Edit,
        "delete" => ToolKind::Delete,
        "move" => ToolKind::Move,
        "search" | "fetch" => ToolKind::Search,
        "execute" => ToolKind::Execute,
        "think" => ToolKind::Think,
        "switch_mode" => ToolKind::SwitchMode,
        _ => ToolKind::Other,
    }
}

fn result(call: &Fields) -> Vec<Block> {
    let shown = content(call, "content").filter_map(|item| Block::from_mcp(&item["content"]));
    let shown: Vec<_> = shown.collect();
    if !shown.is_empty() {
        return shown;
    }
    let raw = call.get("rawOutput");
    let raw = raw.and_then(|raw| raw.as_str().or_else(|| raw["output"].as_str()));
    let raw = raw.filter(|text| !text.is_empty());
    raw.map(Block::text).into_iter().collect()
}

pub fn text_block(text: impl Into<String>) -> ContentBlock {
    ContentBlock::Text(TextContent::new(text))
}

fn git_patch(path: &str, diffs: &[&Value]) -> String {
    let mut patch = format!("diff --git a/{path} b/{path}\n");
    for diff in diffs {
        let side = |key: &str| diff[key].as_str().unwrap_or_default().lines();
        let (before, after): (Vec<_>, Vec<_>) =
            (side("oldText").collect(), side("newText").collect());
        let same = before.iter().zip(&after);
        let start = same.take_while(|(before, after)| before == after).count();
        let (before, after) = (&before[start..], &after[start..]);
        let same = before.iter().rev().zip(after.iter().rev());
        let end = same.take_while(|(before, after)| before == after).count();
        let (before, after) = (&before[..before.len() - end], &after[..after.len() - end]);
        if before.is_empty() && after.is_empty() {
            continue;
        }
        let from = |lines: &[&str]| start + usize::from(!lines.is_empty());
        patch.push_str(&format!(
            "@@ -{},{} +{},{} @@\n",
            from(before),
            before.len(),
            from(after),
            after.len()
        ));
        for (sign, lines) in [("-", before), ("+", after)] {
            lines
                .iter()
                .for_each(|line| patch.extend([sign, line, "\n"]));
        }
    }
    patch
}

use super::{
    McpProxy, ServerTarget, ToolCall, agents_side,
    instructions::{self, Said},
    is_visible_to, legacy_skills, names, structured_output,
};
use crate::{
    log_error,
    mcp::{Answer, Refusal},
    mcp_servers::server_names::assign_name,
    mcp_servers::{ServerCapabilities, ServerSource},
    outpost::Outpost,
    rpc,
    store::connector_names::Names,
};
use meh_link::servers::CONNECTORS_BEFORE;
use meh_proto::id::ThreadId;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{task::JoinSet, time::timeout};
use tracing::Instrument;

const STARTUP_TIMEOUT: Duration = Duration::from_secs(60);
const LIST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_PAGES: usize = 100;
const RESOURCE_LIST_METHODS: [(&str, &str, &str); 2] = [
    ("resources/list", "resources", "uri"),
    (
        "resources/templates/list",
        "resourceTemplates",
        "uriTemplate",
    ),
];

pub type SharedMergedServer = Arc<tokio::sync::OnceCell<Arc<MergedServer>>>;

#[derive(PartialEq)]
pub struct MergedServer {
    max_name_len: usize,
    hello: Value,
    backends: Vec<Backend>,
    tools: Vec<PrefixedTool>,
    prompts: PromptRegistry,
}

#[derive(Default)]
struct PromptRegistry(Mutex<BTreeMap<String, (usize, Value)>>);

impl PartialEq for PromptRegistry {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(PartialEq)]
struct Backend {
    target: ServerTarget,
    prefix: String,
    scheme: String,
    capabilities: Value,
}

#[derive(PartialEq)]
struct PrefixedTool {
    name: String,
    backend: usize,
    definition: Value,
}

#[derive(Default)]
struct CollectedServers {
    servers: Vec<(ServerTarget, ServerCapabilities)>,
    locked_out: Vec<String>,
}

struct ResolvedTool<'a> {
    backend: &'a Backend,
    original_name: Value,
    definition: Option<&'a Value>,
}

impl MergedServer {
    fn build(server: &str, collected: CollectedServers, assigned_names: &mut Names) -> Self {
        let max_name_len = names::longest_in(server);
        let CollectedServers {
            servers,
            locked_out,
        } = collected;
        let servers: Vec<_> = servers
            .into_iter()
            .map(|(target, caps)| {
                (
                    assign_name(&target.name, target.route_key(), assigned_names),
                    target,
                    caps,
                )
            })
            .collect();
        let sections = servers.iter().map(|(prefix, target, caps)| Said {
            name: &target.name,
            prefix: prefix.clone(),
            words: caps.hello["instructions"].as_str().unwrap_or_default(),
        });
        let instructions = instructions::together(&sections.collect::<Vec<_>>(), &locked_out);
        let mut capabilities = Map::from_iter([("tools".to_owned(), json!({}))]);
        let (mut backends, mut tools) = (vec![], vec![]);
        let mut taken = legacy_skills::reserved_tool_names(server);
        let mut schemes = BTreeSet::new();
        for (backend, (prefix, target, caps)) in servers.into_iter().enumerate() {
            let server_caps = caps.hello["capabilities"].clone();
            for (capability, spec) in server_caps.as_object().into_iter().flatten() {
                let merged = capabilities.entry(capability.clone()).or_insert(json!({}));
                if let (Some(merged), Some(spec)) = (merged.as_object_mut(), spec.as_object()) {
                    merged.extend(spec.clone());
                }
            }
            let prefixed = caps.tools.into_iter().map(|definition| {
                let name = definition["name"].as_str().unwrap_or_default();
                let name = names::in_one_server(
                    max_name_len,
                    &prefix,
                    target.route_key(),
                    name,
                    &mut taken,
                );
                PrefixedTool {
                    name,
                    backend,
                    definition,
                }
            });
            tools.extend(prefixed);
            let mut scheme = names::scheme(&prefix);
            while !schemes.insert(scheme.clone()) {
                scheme.push('2');
            }
            backends.push(Backend {
                target,
                prefix,
                scheme,
                capabilities: server_caps,
            });
        }
        let hello = json!({"capabilities": capabilities, "instructions": instructions});
        Self {
            max_name_len,
            hello,
            backends,
            tools,
            prompts: PromptRegistry::default(),
        }
    }

    fn list_tools_response(&self) -> Value {
        let tools = self
            .tools
            .iter()
            .filter(|tool| is_visible_to(&tool.definition, "model"));
        let tools = tools.map(|tool| {
            let mut definition = structured_output::normalize_tool(&tool.definition);
            definition["name"] = json!(tool.name);
            definition
        });
        json!({"tools": tools.collect::<Vec<_>>()})
    }

    fn resolve_tool(&self, name: &Value) -> Result<ResolvedTool<'_>, Refusal> {
        let mut tools = self
            .tools
            .iter()
            .filter(|tool| is_visible_to(&tool.definition, "model"));
        let name = name.as_str().unwrap_or("that");
        if let Some(tool) = tools.find(|tool| tool.name == name) {
            return Ok(ResolvedTool {
                backend: &self.backends[tool.backend],
                original_name: tool.definition["name"].clone(),
                definition: Some(&tool.definition),
            });
        }
        let fallback = self.backends.iter().filter_map(|backend| {
            let rest = name.strip_prefix(&*backend.prefix)?;
            Some((backend, rest.strip_prefix('_')?))
        });
        let (backend, original_name) = fallback
            .min_by_key(|(_, rest)| rest.len())
            .ok_or_else(|| format!("there's no tool called {name}"))?;
        Ok(ResolvedTool {
            backend,
            original_name: json!(original_name),
            definition: None,
        })
    }

    fn register_prompt_name(&self, backend: &Backend, name: &Value) -> String {
        let index = self.backends.iter().position(|one| one == backend);
        let entry = (index.expect("it's one of them"), name.clone());
        let mut known = self.prompts.0.lock().unwrap();
        if let Some((existing, _)) = known.iter().find(|(_, value)| **value == entry) {
            return existing.clone();
        }
        let mut taken = known.keys().cloned().collect();
        let name = name.as_str().unwrap_or_default();
        let name = names::in_one_server(
            self.max_name_len,
            &backend.prefix,
            backend.target.route_key(),
            name,
            &mut taken,
        );
        known.insert(name.clone(), entry);
        name
    }

    fn resolve_prompt(&self, name: &str) -> Option<(&Backend, Value)> {
        let known = self.prompts.0.lock().unwrap();
        let (backend, original_name) = known.get(name)?;
        Some((&self.backends[*backend], original_name.clone()))
    }

    fn backends_with_capability(&self, capability: &str) -> impl Iterator<Item = &Backend> {
        let backends = self.backends.iter();
        backends.filter(move |backend| backend.capabilities[capability].is_object())
    }

    fn resolve_resource_uri<'a>(&self, uri: &'a str) -> Result<(&Backend, &'a str), Refusal> {
        for backend in self.backends_with_capability("resources") {
            let rest = uri.strip_prefix(&*backend.scheme);
            if let Some(rest) = rest.and_then(|rest| rest.strip_prefix('+')) {
                return Ok((backend, rest));
            }
        }
        let mut backends = self.backends_with_capability("resources");
        match (backends.next(), backends.next()) {
            (Some(only), None) => Ok((only, uri)),
            _ => Err(Refusal {
                code: rpc::NOT_FOUND,
                ..format!("start {uri} with its connector's name and a +, as in the list").into()
            }),
        }
    }
}

impl Backend {
    fn prefix_uri(&self, uri: &mut Value) {
        if let Some(text) = uri.as_str() {
            *uri = json!(format!("{}+{text}", self.scheme));
        }
    }

    fn prefix_content_uris(&self, content: Option<&mut Value>) {
        let content = content.and_then(Value::as_array_mut);
        for block in content.into_iter().flatten() {
            let uri = match block["type"].as_str() {
                Some("resource_link") => block.get_mut("uri"),
                Some("resource") => block["resource"].get_mut("uri"),
                _ => None,
            };
            if let Some(uri) = uri {
                self.prefix_uri(uri);
            }
        }
    }
}

impl McpProxy {
    async fn merged_server(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        server: &str,
    ) -> Arc<MergedServer> {
        let cell = {
            let mut merged = self.merged.lock().unwrap();
            let key = (thread, server.to_owned());
            merged.entry(key).or_default().clone()
        };
        let initialized = cell.get_or_init(|| async {
            let collected = self.collect_servers(outpost, thread).await;
            let saved = outpost.worker().connector_names(thread);
            let saved = log_error("couldn't read a thread's connectors", saved).unwrap_or_default();
            let mut assigned = saved.clone();
            let new = MergedServer::build(server, collected, &mut assigned);
            if assigned != saved {
                let updated = outpost.worker().add_connector_names(thread, &assigned);
                log_error("couldn't save a thread's connectors", updated);
            }
            let cells: Vec<_> = self.merged.lock().unwrap().values().cloned().collect();
            let mut existing = cells.iter().filter_map(|cell| cell.get());
            let same = existing.find(|other| ***other == new).cloned();
            same.unwrap_or_else(|| Arc::new(new))
        });
        initialized.await.clone()
    }

    async fn collect_servers(&self, outpost: &Outpost, thread: ThreadId) -> CollectedServers {
        let servers = outpost.servers(thread).into_iter();
        let servers =
            servers.filter(|config| !matches!(config.source, ServerSource::Extension { .. }));
        let mut tasks = JoinSet::new();
        for (order, config) in servers.enumerate() {
            let (outpost, target) = (outpost.clone(), ServerTarget::for_config(&config));
            let discover = async move {
                let caps = outpost
                    .mcp_proxy()
                    .get_capabilities(&outpost, thread, &target);
                let timed_out =
                    |_| Err("it took too long. It's there once this agent starts again".into());
                let caps = timeout(STARTUP_TIMEOUT, caps).await;
                let caps = caps.unwrap_or_else(timed_out);
                let outcome = match caps {
                    Ok(caps) => Ok((target, caps)),
                    Err(why) => {
                        let is_locked_out = config.is_sign_in_error(&why);
                        let mcp_proxy = outpost.mcp_proxy();
                        mcp_proxy
                            .report_server_error(&outpost, thread, &target, why)
                            .await;
                        Err(is_locked_out.then_some(target.name))
                    }
                };
                (order, outcome)
            };
            tasks.spawn(discover.in_current_span());
        }
        let ordered: BTreeMap<_, _> = tasks.join_all().await.into_iter().collect();
        let mut collected = CollectedServers::default();
        for outcome in ordered.into_values() {
            match outcome {
                Ok(entry) => collected.servers.push(entry),
                Err(locked_out) => collected.locked_out.extend(locked_out),
            }
        }
        collected
    }

    pub(super) async fn handle_merged_request(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        (call_id, server): (Option<&str>, &str),
        method: &str,
        mut params: Value,
    ) -> Answer {
        if method == "ping" {
            return Ok(json!({}));
        }
        if server == CONNECTORS_BEFORE
            && method == "tools/call"
            && let Some(answer) = self
                .handle_legacy_skill_call(outpost, thread, &params)
                .await
        {
            return answer;
        }
        let merged = self.merged_server(outpost, thread, server).await;
        if let Some((method, key, uri_field)) = RESOURCE_LIST_METHODS
            .into_iter()
            .find(|(name, ..)| *name == method)
        {
            let prefix =
                |backend: &Backend, item: &mut Value| backend.prefix_uri(&mut item[uri_field]);
            let items = self.collect_and_transform(
                (outpost, thread),
                &merged,
                "resources",
                (method, key),
                prefix,
            );
            return Ok(json!({key: items.await}));
        }
        match method {
            "initialize" => Ok(agents_side::greeting(&params, &merged.hello, server)),
            "tools/list" => Ok(merged.list_tools_response()),
            "tools/call" => {
                let ResolvedTool {
                    backend,
                    original_name,
                    definition,
                } = merged.resolve_tool(&params["name"])?;
                params["name"] = original_name;
                let rewrite =
                    |result: &mut Value| backend.prefix_content_uris(result.get_mut("content"));
                self.call_tool(
                    outpost,
                    thread,
                    ToolCall {
                        id: call_id,
                        target: &backend.target,
                        tool: definition,
                        rewrite_result: Some(&rewrite),
                    },
                    params,
                )
                .await
            }
            "resources/read" => {
                let uri = params["uri"].as_str().unwrap_or_default().to_owned();
                let (backend, uri) = merged.resolve_resource_uri(&uri)?;
                params["uri"] = json!(uri);
                let mut answer = self
                    .request(outpost, thread, &backend.target, method, params)
                    .await?;
                let contents = answer["contents"].as_array_mut();
                for item in contents.into_iter().flatten() {
                    backend.prefix_uri(&mut item["uri"]);
                }
                Ok(answer)
            }
            "prompts/list" => {
                let prompts = self
                    .list_merged_prompts(outpost, thread, &merged)
                    .await
                    .into_iter();
                let prompts = prompts.map(|(name, mut prompt)| {
                    prompt["name"] = json!(name);
                    prompt
                });
                Ok(json!({"prompts": prompts.collect::<Vec<_>>()}))
            }
            "prompts/get" => {
                let (backend, name) = self
                    .resolve_merged_prompt(outpost, thread, &merged, &params["name"])
                    .await?;
                params["name"] = name;
                let mut answer = self
                    .request(outpost, thread, &backend.target, method, params)
                    .await?;
                for message in answer["messages"].as_array_mut().into_iter().flatten() {
                    let mut content = json!([message["content"].take()]);
                    backend.prefix_content_uris(Some(&mut content));
                    message["content"] = content[0].take();
                }
                Ok(answer)
            }
            "completion/complete" => {
                let backend = match params["ref"]["type"].as_str() {
                    Some("ref/prompt") => {
                        let prompt_name = &params["ref"]["name"];
                        let (backend, name) = self
                            .resolve_merged_prompt(outpost, thread, &merged, prompt_name)
                            .await?;
                        params["ref"]["name"] = name;
                        backend
                    }
                    _ => {
                        let uri = params["ref"]["uri"].as_str().unwrap_or_default();
                        let uri = uri.to_owned();
                        let (backend, uri) = merged.resolve_resource_uri(&uri)?;
                        params["ref"]["uri"] = json!(uri);
                        backend
                    }
                };
                self.request(outpost, thread, &backend.target, method, params)
                    .await
            }
            _ => Err(super::unsupported_method(method)),
        }
    }

    async fn collect_and_transform(
        &self,
        (outpost, thread): (&Outpost, ThreadId),
        merged: &MergedServer,
        capability: &str,
        (method, key): (&'static str, &'static str),
        transform: impl Fn(&Backend, &mut Value),
    ) -> Vec<Value> {
        let grouped = self
            .list_from_backends((outpost, thread), merged, capability, (method, key))
            .await;
        let items = grouped.into_iter().flat_map(|(backend, items)| {
            let transform = &transform;
            items.into_iter().map(move |mut item| {
                transform(backend, &mut item);
                item
            })
        });
        items.collect()
    }

    async fn list_from_backends<'a>(
        &self,
        (outpost, thread): (&Outpost, ThreadId),
        merged: &'a MergedServer,
        capability: &str,
        (method, key): (&'static str, &'static str),
    ) -> Vec<(&'a Backend, Vec<Value>)> {
        let mut tasks = JoinSet::new();
        let backends: Vec<_> = merged.backends_with_capability(capability).collect();
        for (order, backend) in backends.iter().enumerate() {
            let (outpost, target) = (outpost.clone(), backend.target.clone());
            let fetch = async move {
                let pages = outpost
                    .mcp_proxy()
                    .fetch_paginated_items(&outpost, thread, &target, method, key);
                let pages = timeout(LIST_TIMEOUT, pages).await;
                match pages.unwrap_or_else(|_| Err("it took too long".into())) {
                    Ok(items) => Some((order, items)),
                    Err(why) => {
                        let why = &why.message;
                        tracing::warn!("exception.message" = %why, "a connector didn't answer {method}");
                        None
                    }
                }
            };
            tasks.spawn(fetch.in_current_span());
        }
        let ordered: BTreeMap<_, _> = tasks.join_all().await.into_iter().flatten().collect();
        let results = ordered
            .into_iter()
            .map(|(order, items)| (backends[order], items));
        results.collect()
    }

    async fn fetch_paginated_items(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        target: &ServerTarget,
        method: &str,
        key: &str,
    ) -> Result<Vec<Value>, Refusal> {
        let (mut items, mut params) = (vec![], json!({}));
        for _ in 0..MAX_PAGES {
            let mut page = self
                .request(outpost, thread, target, method, params)
                .await?;
            if let Value::Array(page_items) = page[key].take() {
                items.extend(page_items);
            }
            let next = page["nextCursor"].take();
            if !next.is_string() {
                break;
            }
            params = json!({"cursor": next});
        }
        Ok(items)
    }

    async fn list_merged_prompts(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        merged: &MergedServer,
    ) -> Vec<(String, Value)> {
        let grouped = self.list_from_backends(
            (outpost, thread),
            merged,
            "prompts",
            ("prompts/list", "prompts"),
        );
        let grouped = grouped.await;
        let mut prompts = vec![];
        for (backend, items) in grouped {
            for item in items {
                prompts.push((merged.register_prompt_name(backend, &item["name"]), item));
            }
        }
        prompts
    }

    async fn resolve_merged_prompt<'a>(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        merged: &'a MergedServer,
        prompt_name: &Value,
    ) -> Result<(&'a Backend, Value), Refusal> {
        let prompt_name = prompt_name.as_str().unwrap_or("that");
        if let Some(known) = merged.resolve_prompt(prompt_name) {
            return Ok(known);
        }
        self.list_merged_prompts(outpost, thread, merged).await;
        merged.resolve_prompt(prompt_name).ok_or_else(|| Refusal {
            code: rpc::INVALID_PARAMS,
            ..format!("there's no prompt called {prompt_name}").into()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{mcp::Listed, mcp_servers::ServerConfig};
    use meh_link::{
        servers::CONNECTORS,
        shared::{Connector, McpServer, UsedIn},
    };
    use meh_proto::id::ConnectorId;

    fn test_merged(names: [&str; 2]) -> MergedServer {
        let servers = [1, 2].into_iter().zip(names).map(|(id, name)| {
            let connector = Connector {
                name: name.to_owned(),
                server: McpServer::Command {
                    command: "notes".into(),
                    args: vec![],
                    secrets: vec![],
                },
                used_in: UsedIn::default(),
            };
            let config = ServerConfig::from_connector(ConnectorId::made_at(id), &connector);
            let listed = Listed {
                tools: vec![],
                fresh_for_ms: None,
                skills: None,
            };
            let hello = json!({"capabilities": {"prompts": {}}});
            (
                ServerTarget::for_config(&config),
                ServerCapabilities::new(&config, &hello, listed, None),
            )
        });
        let collected = CollectedServers {
            servers: servers.collect(),
            ..CollectedServers::default()
        };
        MergedServer::build(CONNECTORS, collected, &mut Names::new())
    }

    #[test]
    fn a_running_agent_finds_each_tool_by_the_name_it_was_given() {
        let connector = Connector {
            name: "Skill".into(),
            server: McpServer::Command {
                command: "skill".into(),
                args: vec![],
                secrets: vec![],
            },
            used_in: UsedIn::default(),
        };
        let config = ServerConfig::from_connector(ConnectorId::made_at(1), &connector);
        let long = "finds_everything_there_is_to_find_out";
        let tool_names = |server: &str, mut assigned_names: Names| {
            let listed = Listed {
                tools: vec![json!({"name": "load"}), json!({"name": long})],
                fresh_for_ms: None,
                skills: None,
            };
            let hello = json!({"capabilities": {"tools": {}}});
            let caps = ServerCapabilities::new(&config, &hello, listed, None);
            let collected = CollectedServers {
                servers: vec![(ServerTarget::for_config(&config), caps)],
                ..CollectedServers::default()
            };
            let merged = MergedServer::build(server, collected, &mut assigned_names);
            merged
                .tools
                .into_iter()
                .map(|tool| tool.name)
                .collect::<Vec<_>>()
        };
        let full = format!("skill_{long}");
        assert_eq!(full.len(), 43);
        let current = tool_names(CONNECTORS, Names::new());
        assert_eq!((&*current[0], current[1].len()), ("skill_load", 39));
        let saved = || Names::from([("skill".to_owned(), config.leads())]);
        let legacy = tool_names(CONNECTORS_BEFORE, saved());
        assert!(
            legacy[0].starts_with("skill_load_"),
            "ours had it: {legacy:?}"
        );
        assert_eq!(legacy[1], full);
        let ours = Names::from([("skill".to_owned(), "meh".to_owned())]);
        let legacy = tool_names(CONNECTORS_BEFORE, ours);
        assert_eq!(legacy[0], "skill-2_load");
    }

    #[test]
    fn a_prompts_name_stays_with_its_connector_when_the_other_doesnt_answer() {
        let merged = test_merged(["a", "a_b"]);
        let [first, second] = [&merged.backends[0], &merged.backends[1]];
        let own = merged.register_prompt_name(first, &json!("b_c"));
        let other = merged.register_prompt_name(second, &json!("c"));
        assert_eq!(own, "a_b_c");
        assert_ne!(other, own);
        assert_eq!(merged.register_prompt_name(second, &json!("c")), other);
        let (backend, name) = merged.resolve_prompt("a_b_c").unwrap();
        assert!(backend == first && name == "b_c");
        assert!(merged.resolve_prompt("a_d").is_none());
    }
}

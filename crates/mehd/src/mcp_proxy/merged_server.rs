use super::{
    McpProxy, ServerTarget, ToolCall, agents_side,
    instructions::{self, Said},
    is_visible_to, legacy_skills, names, structured_output,
};
use crate::{local_device::LocalDevice, log_error, rpc, store::connector_names::Names};
use meh_daemon_common::{
    mcp::{Answer, Refusal},
    mcp_servers::{ServerCapabilities, ServerSource},
};
use meh_harness::{OnDevice, ToolLoading};
use meh_link::servers::{CONNECTORS, CONNECTORS_BEFORE};
use meh_proto::{
    event::{StepMcp, StepMcpSource},
    id::ThreadId,
};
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
    locked_out: Vec<String>,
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
    instructions: String,
}

#[derive(PartialEq)]
struct PrefixedTool {
    name: String,
    former_name: String,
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
                    names::assign_prefix(&target.name, target.route_key(), assigned_names),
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
        let mut former_taken = taken.clone();
        let mut schemes = BTreeSet::new();
        for (backend, (prefix, target, caps)) in servers.into_iter().enumerate() {
            let server_caps = caps.hello["capabilities"].clone();
            for (capability, spec) in server_caps.as_object().into_iter().flatten() {
                let merged = capabilities.entry(capability.clone()).or_insert(json!({}));
                if let (Some(merged), Some(spec)) = (merged.as_object_mut(), spec.as_object()) {
                    merged.extend(spec.clone());
                }
            }
            let assigned = names::assign_tool_names(&caps.tools);
            let prefixed = caps.tools.into_iter().zip(assigned);
            let prefixed = prefixed.map(|(definition, name)| {
                let in_one_server = |name: &str, taken: &mut BTreeSet<String>| {
                    names::in_one_server(max_name_len, &prefix, target.route_key(), name, taken)
                };
                let own = definition["name"].as_str().unwrap_or_default();
                PrefixedTool {
                    name: in_one_server(&name, &mut taken),
                    former_name: in_one_server(own, &mut former_taken),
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
                instructions: caps.hello["instructions"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            });
        }
        let hello = json!({"capabilities": capabilities, "instructions": instructions});
        Self {
            max_name_len,
            hello,
            backends,
            tools,
            prompts: PromptRegistry::default(),
            locked_out,
        }
    }

    fn said(&self) -> Vec<Said<'_>> {
        let backends = self.backends.iter();
        let said = backends.map(|backend| Said {
            name: &backend.target.name,
            prefix: backend.prefix.clone(),
            words: &backend.instructions,
        });
        said.collect()
    }

    fn list_tools_response(&self, agent: Option<&dyn OnDevice>) -> Value {
        let tools = self
            .tools
            .iter()
            .filter(|tool| is_visible_to(&tool.definition, "model"));
        let tools = tools.map(|tool| {
            let mut definition = structured_output::normalize_tool(&tool.definition);
            definition["name"] = json!(tool.name);
            definition
        });
        let instructions = agent
            .filter(|agent| !agent.shows_server_instructions())
            .and_then(|agent| {
                instructions::tool(
                    &self.said(),
                    &self.locked_out,
                    agent.tool_meta(ToolLoading::Eager),
                )
            });
        json!({"tools": instructions.into_iter().chain(tools).collect::<Vec<_>>()})
    }

    fn resolve_tool(&self, name: &Value) -> Result<ResolvedTool<'_>, Refusal> {
        let mut tools = self
            .tools
            .iter()
            .filter(|tool| is_visible_to(&tool.definition, "model"));
        let name = name.as_str().unwrap_or("that");
        if let Some(tool) = tools.find(|tool| tool.name == name || tool.former_name == name) {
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

    pub(super) fn backend_supports_resources(&self, target: &ServerTarget) -> Option<bool> {
        self.backends
            .iter()
            .find(|backend| backend.target == *target)
            .map(|backend| backend.capabilities["resources"].is_object())
    }

    pub(super) fn resolve_tool_backend(&self, tool: &str) -> Option<(&ServerTarget, &str, bool)> {
        let resolved = self.resolve_tool(&json!(tool)).ok()?;
        Some((
            &resolved.backend.target,
            &resolved.backend.scheme,
            resolved.backend.capabilities["resources"].is_object(),
        ))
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
    pub fn resolve_step_mcp(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        mcp: StepMcp,
    ) -> Option<StepMcp> {
        let StepMcpSource::Server { name: server } = mcp.source else {
            return None;
        };
        let (source, tool) = self.resolve_tool_source(local_device, thread, &server, &mcp.tool)?;
        let source = match source {
            ServerSource::Service {
                id, installation, ..
            } => StepMcpSource::Service {
                extension: id.to_string(),
                installation: installation.to_string(),
            },
            ServerSource::Extension { id, mark } => StepMcpSource::Extension {
                extension: id.to_string(),
                mark: mark.to_string(),
            },
            ServerSource::ExtensionTools { id, mark } => StepMcpSource::Extension {
                extension: id.to_string(),
                mark: mark.to_string(),
            },
            ServerSource::Connector(_) => return None,
        };
        Some(StepMcp {
            source,
            tool,
            input: StepMcp::bounded_input(mcp.input),
        })
    }

    pub fn resolve_tool_source(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        server: &str,
        tool: &str,
    ) -> Option<(ServerSource, String)> {
        let servers = local_device.servers(thread);
        if server == CONNECTORS || server == CONNECTORS_BEFORE {
            let cell = self
                .merged
                .lock()
                .unwrap()
                .get(&(thread, server.to_owned()))
                .cloned()?;
            let merged = cell.get()?;
            let resolved = merged.resolve_tool(&json!(tool)).ok()?;
            resolved.definition?;
            let original = resolved.original_name.as_str()?.to_owned();
            let config = servers
                .into_iter()
                .find(|config| resolved.backend.target.matches_config(config))?;
            return Some((config.source, original));
        }
        let config = local_device.extension_server(thread, server)?;
        let advertised = self
            .advertised
            .lock()
            .unwrap()
            .get(&(thread, config.name.clone()))
            .cloned()?;
        let longest = names::longest_in(&config.name);
        let tool = names::find_tool(longest, &advertised.tools, tool);
        let tool = tool.filter(|definition| is_visible_to(definition, "model"))?;
        Some((config.source, tool["name"].as_str()?.to_owned()))
    }

    pub(super) fn resolve_tool_resource_server(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        server: &str,
        tool: &str,
    ) -> Option<(
        meh_daemon_common::mcp_servers::ServerConfig,
        Option<String>,
        bool,
    )> {
        let servers = local_device.servers(thread);
        if server == CONNECTORS || server == CONNECTORS_BEFORE {
            if let Some(cell) = self
                .merged
                .lock()
                .unwrap()
                .get(&(thread, server.to_owned()))
                .cloned()
                && let Some(merged) = cell.get()
                && let Some((target, scheme, supports_resources)) =
                    merged.resolve_tool_backend(tool)
            {
                let config = servers
                    .into_iter()
                    .find(|config| target.matches_config(config))?;
                return Some((config, Some(scheme.to_owned()), supports_resources));
            }
            let saved = local_device.worker().connector_names(thread).ok()?;
            let (prefix, leads) = saved
                .iter()
                .filter(|(prefix, _)| {
                    tool.strip_prefix(prefix.as_str())
                        .is_some_and(|rest| rest.starts_with('_'))
                })
                .max_by_key(|(prefix, _)| prefix.len())?;
            let config = servers
                .into_iter()
                .find(|config| config.leads() == *leads)?;
            let supports_resources = local_device
                .connectors()
                .learned(&config)
                .is_some_and(|caps| caps.hello["capabilities"]["resources"].is_object());
            return Some((config, Some(names::scheme(prefix)), supports_resources));
        }
        let config = local_device.extension_server(thread, server)?;
        let supports_resources = self
            .advertised
            .lock()
            .unwrap()
            .get(&(thread, config.name.clone()))
            .map(|advertised| advertised.hello["capabilities"]["resources"].is_object())
            .or_else(|| {
                local_device
                    .connectors()
                    .learned(&config)
                    .map(|caps| caps.hello["capabilities"]["resources"].is_object())
            })
            .unwrap_or(false);
        Some((config, None, supports_resources))
    }

    async fn merged_server(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        server: &str,
    ) -> Arc<MergedServer> {
        let cell = {
            let mut merged = self.merged.lock().unwrap();
            let key = (thread, server.to_owned());
            merged.entry(key).or_default().clone()
        };
        let initialized = cell.get_or_init(|| async {
            let collected = self.collect_servers(local_device, thread).await;
            let saved = local_device.worker().connector_names(thread);
            let saved = log_error("couldn't read a thread's connectors", saved).unwrap_or_default();
            let mut assigned = saved.clone();
            let new = MergedServer::build(server, collected, &mut assigned);
            if assigned != saved {
                let updated = local_device.worker().add_connector_names(thread, &assigned);
                log_error("couldn't save a thread's connectors", updated);
            }
            let cells: Vec<_> = self.merged.lock().unwrap().values().cloned().collect();
            let mut existing = cells.iter().filter_map(|cell| cell.get());
            let same = existing.find(|other| ***other == new).cloned();
            same.unwrap_or_else(|| Arc::new(new))
        });
        initialized.await.clone()
    }

    async fn collect_servers(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
    ) -> CollectedServers {
        let servers = local_device.servers(thread).into_iter();
        let servers =
            servers.filter(|config| !matches!(config.source, ServerSource::Extension { .. }));
        let mut tasks = JoinSet::new();
        for (order, config) in servers.enumerate() {
            let (local_device, target) = (local_device.clone(), ServerTarget::for_config(&config));
            let discover = async move {
                let caps =
                    local_device
                        .mcp_proxy()
                        .get_capabilities(&local_device, thread, &target);
                let timed_out =
                    |_| Err("it took too long. It's there once this agent starts again".into());
                let caps = timeout(STARTUP_TIMEOUT, caps).await;
                let caps = caps.unwrap_or_else(timed_out);
                let outcome = match caps {
                    Ok(caps) => Ok((target, caps)),
                    Err(why) => {
                        let is_locked_out = config.is_sign_in_error(&why);
                        let mcp_proxy = local_device.mcp_proxy();
                        mcp_proxy
                            .report_server_error(&local_device, thread, &target, why)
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
        local_device: &LocalDevice,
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
                .handle_legacy_skill_call(local_device, thread, &params)
                .await
        {
            return answer;
        }
        let merged = || self.merged_server(local_device, thread, server);
        if let Some((method, key, uri_field)) = RESOURCE_LIST_METHODS
            .into_iter()
            .find(|(name, ..)| *name == method)
        {
            let merged = merged().await;
            let grouped = self.list_from_backends(
                (local_device, thread),
                &merged,
                "resources",
                (method, key),
            );
            let items = grouped.await.into_iter().flat_map(|(backend, items)| {
                items.into_iter().map(move |mut item| {
                    backend.prefix_uri(&mut item[uri_field]);
                    item
                })
            });
            return Ok(json!({key: items.collect::<Vec<_>>()}));
        }
        match method {
            "initialize" => Ok(agents_side::greeting(
                &params,
                &merged().await.hello,
                server,
            )),
            "tools/list" => {
                let agent = crate::tools::on_device_of(local_device, thread);
                Ok(merged().await.list_tools_response(agent.as_deref()))
            }
            "tools/call" if params["name"] == instructions::TOOL => {
                let merged = merged().await;
                let text = instructions::on_request(&merged.said(), &merged.locked_out);
                Ok(json!({"content": [{"type": "text", "text": text}]}))
            }
            "tools/call" => {
                let merged = merged().await;
                let ResolvedTool {
                    backend,
                    original_name,
                    definition,
                } = merged.resolve_tool(&params["name"])?;
                params["name"] = original_name;
                let rewrite =
                    |result: &mut Value| backend.prefix_content_uris(result.get_mut("content"));
                self.call_tool(
                    local_device,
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
                let merged = merged().await;
                let uri = params["uri"].as_str().unwrap_or_default().to_owned();
                let (backend, uri) = merged.resolve_resource_uri(&uri)?;
                params["uri"] = json!(uri);
                let mut answer = self
                    .request(local_device, thread, &backend.target, method, params)
                    .await?;
                let contents = answer["contents"].as_array_mut();
                for item in contents.into_iter().flatten() {
                    backend.prefix_uri(&mut item["uri"]);
                }
                Ok(answer)
            }
            "prompts/list" => {
                let merged = merged().await;
                let prompts = self
                    .list_merged_prompts(local_device, thread, &merged)
                    .await
                    .into_iter();
                let prompts = prompts.map(|(name, mut prompt)| {
                    prompt["name"] = json!(name);
                    prompt
                });
                Ok(json!({"prompts": prompts.collect::<Vec<_>>()}))
            }
            "prompts/get" => {
                let merged = merged().await;
                let (backend, name) = self
                    .resolve_merged_prompt(local_device, thread, &merged, &params["name"])
                    .await?;
                params["name"] = name;
                let mut answer = self
                    .request(local_device, thread, &backend.target, method, params)
                    .await?;
                for message in answer["messages"].as_array_mut().into_iter().flatten() {
                    let mut content = json!([message["content"].take()]);
                    backend.prefix_content_uris(Some(&mut content));
                    message["content"] = content[0].take();
                }
                Ok(answer)
            }
            "completion/complete" => {
                let merged = merged().await;
                let backend = match params["ref"]["type"].as_str() {
                    Some("ref/prompt") => {
                        let prompt_name = &params["ref"]["name"];
                        let (backend, name) = self
                            .resolve_merged_prompt(local_device, thread, &merged, prompt_name)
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
                self.request(local_device, thread, &backend.target, method, params)
                    .await
            }
            _ => Err(super::unsupported_method(method)),
        }
    }

    async fn list_from_backends<'a>(
        &self,
        (local_device, thread): (&LocalDevice, ThreadId),
        merged: &'a MergedServer,
        capability: &str,
        (method, key): (&'static str, &'static str),
    ) -> Vec<(&'a Backend, Vec<Value>)> {
        let mut tasks = JoinSet::new();
        let backends: Vec<_> = merged.backends_with_capability(capability).collect();
        for (order, backend) in backends.iter().enumerate() {
            let (local_device, target) = (local_device.clone(), backend.target.clone());
            let fetch = async move {
                let pages = local_device.mcp_proxy().fetch_paginated_items(
                    &local_device,
                    thread,
                    &target,
                    method,
                    key,
                );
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
        local_device: &LocalDevice,
        thread: ThreadId,
        target: &ServerTarget,
        method: &str,
        key: &str,
    ) -> Result<Vec<Value>, Refusal> {
        let (mut items, mut params) = (vec![], json!({}));
        for _ in 0..MAX_PAGES {
            let mut page = self
                .request(local_device, thread, target, method, params)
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
        local_device: &LocalDevice,
        thread: ThreadId,
        merged: &MergedServer,
    ) -> Vec<(String, Value)> {
        let grouped = self.list_from_backends(
            (local_device, thread),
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
        local_device: &LocalDevice,
        thread: ThreadId,
        merged: &'a MergedServer,
        prompt_name: &Value,
    ) -> Result<(&'a Backend, Value), Refusal> {
        let prompt_name = prompt_name.as_str().unwrap_or("that");
        if let Some(known) = merged.resolve_prompt(prompt_name) {
            return Ok(known);
        }
        self.list_merged_prompts(local_device, thread, merged).await;
        merged.resolve_prompt(prompt_name).ok_or_else(|| Refusal {
            code: rpc::INVALID_PARAMS,
            ..format!("there's no prompt called {prompt_name}").into()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_daemon_common::{mcp::Listed, mcp_servers::ServerConfig};
    use meh_link::{
        servers::CONNECTORS,
        shared::{Connector, McpServer, ProjectScope},
    };
    use meh_proto::id::ConnectorId;

    fn test_server(id: u64, name: &str, tools: Vec<Value>) -> (ServerTarget, ServerCapabilities) {
        let connector = Connector {
            name: name.to_owned(),
            server: McpServer::Command {
                command: "notes".into(),
                args: vec![],
                secrets: vec![],
            },
            used_in: ProjectScope::default(),
        };
        let config = ServerConfig::from_connector(ConnectorId::made_at(id), &connector);
        let listed = Listed {
            tools,
            fresh_for_ms: None,
            skills: None,
        };
        let hello = json!({"capabilities": {"prompts": {}, "tools": {}}});
        (
            ServerTarget::for_config(&config),
            ServerCapabilities::new(&config, &hello, listed, None),
        )
    }

    fn test_merged(names: [&str; 2]) -> MergedServer {
        let servers = [1, 2].into_iter().zip(names);
        let servers = servers.map(|(id, name)| test_server(id, name, vec![]));
        let collected = CollectedServers {
            servers: servers.collect(),
            ..CollectedServers::default()
        };
        MergedServer::build(CONNECTORS, collected, &mut Names::new())
    }

    #[test]
    fn a_running_agent_finds_each_tool_by_the_name_it_was_given() {
        let long = "finds_everything_there_is_to_find_out";
        let tools = vec![json!({"name": "load"}), json!({"name": long})];
        let skill = test_server(1, "Skill", tools);
        let tool_names = |server: &str, mut assigned_names: Names| {
            let collected = CollectedServers {
                servers: vec![skill.clone()],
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
        let saved = || Names::from([("skill".to_owned(), skill.0.route_key.clone().unwrap())]);
        let legacy = tool_names(CONNECTORS_BEFORE, saved());
        assert!(
            legacy[0].starts_with("skill_load_"),
            "ours had it: {legacy:?}"
        );
        assert_eq!(legacy[1], full);
        let ours = Names::from([("skill".to_owned(), "meh".to_owned())]);
        let legacy = tool_names(CONNECTORS_BEFORE, ours);
        assert_eq!(legacy[0], "skill2_load");
    }

    #[test]
    fn a_tool_keeps_its_old_name_and_never_gets_another_connectors_call() {
        let tool = |name: &str| vec![json!({"name": name})];
        let servers = vec![
            test_server(1, "pub-test", tool("ping")),
            test_server(2, "pub", tool("test_ping")),
            test_server(3, "Google Drive", tool("list-files")),
            test_server(4, "日本語", tool("instructions")),
        ];
        let mut assigned = Names::new();
        let mut merged = |servers: &[(ServerTarget, ServerCapabilities)]| {
            let collected = CollectedServers {
                servers: servers.to_vec(),
                ..CollectedServers::default()
            };
            MergedServer::build(CONNECTORS, collected, &mut assigned)
        };
        let all = merged(&servers);
        let given: Vec<_> = all.tools.iter().map(|tool| &*tool.name).collect();
        let expected = [
            "pub_test_ping",
            "pub2_test_ping",
            "google_drive_list_files",
            "connector_instructions",
        ];
        assert_eq!(given, expected);
        let own = |merged: &MergedServer, name: &str| {
            let tool = merged.resolve_tool(&json!(name)).ok()?;
            Some(tool.original_name.as_str().unwrap().to_owned())
        };
        for name in ["google_drive_list_files", "google_drive_list-files"] {
            assert_eq!(own(&all, name).as_deref(), Some("list-files"));
        }

        let without_the_first = merged(&servers[1..]);
        assert_eq!(own(&without_the_first, "pub_test_ping"), None);
        assert_eq!(without_the_first.tools[0].name, "pub2_test_ping");
    }

    #[test]
    fn only_an_agent_that_doesnt_get_instructions_has_a_tool_for_them() {
        use meh_proto::profile::Harness;
        let (target, mut caps) = test_server(1, "Board", vec![json!({"name": "check_in"})]);
        caps.hello["instructions"] = json!("Call `check_in` first. Then go on.");
        let collected = CollectedServers {
            servers: vec![(target, caps)],
            ..CollectedServers::default()
        };
        let merged = MergedServer::build(CONNECTORS, collected, &mut Names::new());
        let seen_by = |harness| {
            let agent = crate::harness::on_device(harness);
            merged.list_tools_response(Some(&*agent))["tools"].take()
        };
        let own = json!([{"name": "board_check_in"}]);
        assert_eq!(seen_by(Harness::ClaudeCode), own);
        assert_eq!(seen_by(Harness::Codex), own);
        let seen = seen_by(Harness::Antigravity);
        assert_eq!(seen[0]["name"], instructions::TOOL);
        assert_eq!(seen[0]["_meta"], json!({"antigravity/alwaysLoad": true}));
        let description = seen[0]["description"].as_str().unwrap();
        assert!(description.ends_with("- board_: Call `check_in` first"));
        assert_eq!(seen[1], own[0]);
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

    #[test]
    fn resolve_tool_maps_prefixed_and_truncated_service_tools_to_original_names() {
        let config = ServerConfig {
            name: "sentry".into(),
            source: ServerSource::Service {
                id: "sentry".parse().unwrap(),
                installation: "inst-1".into(),
                word: Some("Sentry-Bearer".into()),
            },
            server: McpServer::Http {
                url: "https://mcp.sentry.dev/mcp".into(),
                secrets: BTreeMap::new(),
                sign_in: true,
            },
            runs: meh_daemon_common::mcp_servers::ServerLifetime::Thread,
        };
        let long_name = "find_everything_there_is_about_a_customer_and_more";
        let listed = Listed {
            tools: vec![
                json!({"name": "get_issue_details"}),
                json!({"name": long_name}),
            ],
            fresh_for_ms: None,
            skills: None,
        };
        let hello = json!({"capabilities": {"tools": {}}});
        let caps = ServerCapabilities::new(&config, &hello, listed, None);
        let collected = CollectedServers {
            servers: vec![(ServerTarget::for_config(&config), caps)],
            ..CollectedServers::default()
        };
        let merged = MergedServer::build(CONNECTORS, collected, &mut Names::new());
        let advertised: Vec<_> = merged.tools.iter().map(|tool| tool.name.clone()).collect();
        assert_eq!(advertised[0], "sentry_get_issue_details");
        assert_ne!(advertised[1], format!("sentry_{long_name}"));

        let first = merged.resolve_tool(&json!(&advertised[0])).unwrap();
        assert!(first.backend.target.matches_config(&config));
        assert_eq!(first.original_name, json!("get_issue_details"));

        let second = merged.resolve_tool(&json!(&advertised[1])).unwrap();
        assert!(second.backend.target.matches_config(&config));
        assert_eq!(second.original_name, json!(long_name));
        assert!(second.definition.is_some());

        let unadvertised = merged.resolve_tool(&json!("sentry_made_up_tool")).unwrap();
        assert!(unadvertised.definition.is_none());
        assert!(ServerTarget::for_config(&config).route_key.is_some());
    }

    #[tokio::test]
    async fn unsupported_merged_methods_return_before_initializing_servers() {
        let folder = meh_testing::TestDir::new();
        let local_device = crate::test_worker::local_device(&folder);
        let thread = ThreadId::made_at(1);
        for method in ["server/discover", "subscriptions/listen"] {
            let refused = local_device
                .mcp_proxy()
                .handle_agent_request(&local_device, thread, CONNECTORS, method, json!({}))
                .await
                .unwrap_err();
            assert_eq!(refused.code, rpc::NO_METHOD, "{method}");
        }
        assert!(local_device.mcp_proxy().merged.lock().unwrap().is_empty());
    }
}

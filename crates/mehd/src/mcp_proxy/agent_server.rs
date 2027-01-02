use super::{
    McpProxy, ServerTarget, ToolCall, agents_side, instructions, is_visible_to, names,
    structured_output, unsupported_method,
};
use crate::{local_device::LocalDevice, tools::on_device_of};
use meh_daemon_common::{
    mcp::{self, Answer, Refusal},
    mcp_servers::{ServerCapabilities, ServerConfig, ServerSource},
};
use meh_harness::{OnDevice, ToolLoading};
use meh_proto::{
    event::{StepMcp, StepMcpSource},
    id::ThreadId,
};
use serde_json::{Value, json};
use std::{collections::hash_map::Entry, sync::Arc, time::Duration};
use tokio::{sync::OnceCell, time::timeout};

const STARTUP_TIMEOUT: Duration = Duration::from_secs(25);

pub type SharedAgentServer = Arc<OnceCell<Arc<AgentServer>>>;

#[derive(PartialEq)]
pub struct AgentServer {
    config: ServerConfig,
    longest_tool_name: usize,
    hello: Value,
    tools: Vec<Value>,
    instructions_tool: Option<Value>,
    is_available: bool,
}

pub struct ToolResourceServer {
    pub config: ServerConfig,
    pub scheme: Option<String>,
    pub supports_resources: bool,
}

impl AgentServer {
    fn build(
        name: &str,
        config: ServerConfig,
        found: Result<ServerCapabilities, String>,
        agent: Option<&dyn OnDevice>,
    ) -> Self {
        let is_available = found.is_ok();
        let (mut hello, tools) = match found {
            Ok(capabilities) => (capabilities.hello, capabilities.tools),
            Err(why) => {
                let instructions = format!("This server has no tools now: {why}.");
                (json!({"instructions": instructions}), vec![])
            }
        };
        if !hello["capabilities"].is_object() {
            hello["capabilities"] = json!({});
        }
        hello["capabilities"]["tools"] = json!({});
        let words = hello["instructions"].as_str().unwrap_or_default();
        let words = instructions::for_agent(words);
        let is_shown = agent.is_none_or(|agent| agent.shows_server_instructions());
        let has_tools = tools.iter().any(|tool| is_visible_to(tool, "model"));
        let needs_tool = !words.is_empty() && !(is_shown && has_tools);
        let longest_tool_name = names::longest_in(name);
        let instructions_tool = needs_tool.then(|| {
            let listed = names::rename_tools(longest_tool_name, &tools);
            let is_free = |name: &String| listed.iter().chain(&tools).all(|it| it["name"] != *name);
            let mut names = instructions::tool_names();
            let name = names.find(is_free).expect("there's always another number");
            let meta = agent.and_then(|agent| agent.tool_meta(ToolLoading::Eager));
            instructions::tool(&name, &words, meta)
        });
        hello["instructions"] = match words.is_empty() {
            true => Value::Null,
            false => words.into(),
        };
        Self {
            config,
            longest_tool_name,
            hello,
            tools,
            instructions_tool,
            is_available,
        }
    }

    fn list_tools_response(&self) -> Value {
        let tools: Vec<_> = self
            .tools
            .iter()
            .map(structured_output::normalize_tool)
            .collect();
        let mut tools = names::rename_tools(self.longest_tool_name, &tools);
        tools.retain(|tool| is_visible_to(tool, "model"));
        let instructions = self.instructions_tool.iter().cloned();
        json!({"tools": instructions.chain(tools).collect::<Vec<_>>()})
    }

    fn find_tool(&self, name: &str) -> Option<&Value> {
        let tool = names::find_tool(self.longest_tool_name, &self.tools, name);
        tool.filter(|tool| is_visible_to(tool, "model"))
    }

    fn is_instructions_tool(&self, name: &Value) -> bool {
        let tool = self.instructions_tool.as_ref();
        tool.is_some_and(|tool| tool["name"] == *name)
    }

    fn supports_resources(&self) -> bool {
        self.hello["capabilities"]["resources"].is_object()
    }
}

impl McpProxy {
    fn start_agent_servers(&self, local_device: &LocalDevice, thread: ThreadId) {
        for name in local_device.agent_server_names(thread) {
            let key = (thread, name.clone());
            match self.agent_servers.lock().unwrap().entry(key) {
                Entry::Occupied(_) => continue,
                Entry::Vacant(entry) => entry.insert(SharedAgentServer::default()),
            };
            let local_device = local_device.clone();
            self.spawn_tracked(thread, async move {
                if let Ok(config) = local_device.agent_server(thread, &name) {
                    let mcp_proxy = local_device.mcp_proxy();
                    mcp_proxy
                        .initialize_agent_server(&local_device, thread, &name, &config)
                        .await;
                }
            });
        }
    }

    async fn get_agent_server(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        name: &str,
        config: &ServerConfig,
    ) -> Result<Arc<AgentServer>, Refusal> {
        if let Some(known) = self.known_agent_server(thread, name) {
            return Ok(known);
        }
        let (local_device, name, config) = (local_device.clone(), name.to_owned(), config.clone());
        let initialized = self.spawn_tracked(thread, async move {
            let mcp_proxy = local_device.mcp_proxy();
            mcp_proxy
                .initialize_agent_server(&local_device, thread, &name, &config)
                .await
        });
        initialized.await.map_err(|_| "it was stopped".into())
    }

    async fn initialize_agent_server(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        name: &str,
        config: &ServerConfig,
    ) -> Arc<AgentServer> {
        let cell = {
            let mut servers = self.agent_servers.lock().unwrap();
            servers
                .entry((thread, name.to_owned()))
                .or_default()
                .clone()
        };
        let initialized = cell.get_or_init(|| async {
            let found = self.discover_for_agent(local_device, thread, config).await;
            let agent = on_device_of(local_device, thread);
            let new = AgentServer::build(name, config.clone(), found, agent.as_deref());
            let servers = self.agent_servers.lock().unwrap();
            let mut existing = servers.values().filter_map(|cell| cell.get());
            let same = existing.find(|other| ***other == new).cloned();
            same.unwrap_or_else(|| Arc::new(new))
        });
        initialized.await.clone()
    }

    async fn discover_for_agent(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        config: &ServerConfig,
    ) -> Result<ServerCapabilities, String> {
        let target = ServerTarget::for_config(config);
        let found = self.get_capabilities(local_device, thread, &target);
        let found = timeout(STARTUP_TIMEOUT, found).await.unwrap_or_else(|_| {
            Err("it took too long. It's there once this agent starts again".into())
        });
        let why = match found {
            Ok(capabilities) => return Ok(capabilities),
            Err(why) => why,
        };
        let needs_sign_in = config.is_sign_in_error(&why);
        let why = self
            .report_server_error(local_device, thread, &target, why)
            .await;
        Err(match needs_sign_in {
            true => format!("the person has to sign in to {} in meh", config.name),
            false => why.message.trim_end_matches('.').to_owned(),
        })
    }

    fn known_agent_server(&self, thread: ThreadId, name: &str) -> Option<Arc<AgentServer>> {
        let servers = self.agent_servers.lock().unwrap();
        servers.get(&(thread, name.to_owned()))?.get().cloned()
    }

    fn ready_agent_server(&self, thread: ThreadId, name: &str) -> Option<Arc<AgentServer>> {
        let server = self.known_agent_server(thread, name);
        server.filter(|server| server.is_available)
    }

    pub(super) async fn handle_agent_server_request(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        (call_id, name): (Option<&str>, &str),
        method: &str,
        params: Value,
    ) -> Answer {
        if method == "tools/list"
            && let Some(known) = self.known_agent_server(thread, name)
        {
            return Ok(known.list_tools_response());
        }
        if method == "ping" {
            return Ok(json!({}));
        }
        let config = local_device.agent_server(thread, name)?;
        let target = ServerTarget::for_config(&config);
        let server = || self.get_agent_server(local_device, thread, name, &config);
        match method {
            "initialize" => {
                self.start_agent_servers(local_device, thread);
                Ok(agents_side::greeting(&params, &server().await?.hello, name))
            }
            "tools/list" => Ok(server().await?.list_tools_response()),
            "tools/call" => {
                let server = server().await?;
                if server.is_instructions_tool(&params["name"]) {
                    let text = &server.hello["instructions"];
                    return Ok(json!({"content": [{"type": "text", "text": text}]}));
                }
                let tool = params["name"].as_str().and_then(|it| server.find_tool(it));
                let call = ToolCall {
                    id: call_id,
                    target: &target,
                    tool: tool.filter(|_| server.config == config),
                    longest_name: server.longest_tool_name,
                    rewrite_result: None,
                };
                self.call_tool(local_device, thread, call, params).await
            }
            method if mcp::is_passed_on(method) => {
                self.request(local_device, thread, &target, method, params)
                    .await
            }
            _ => Err(unsupported_method(method)),
        }
    }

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
        if server == super::legacy_connectors::NAME {
            return self.resolve_merged_tool_source(local_device, thread, tool);
        }
        let config = local_device.agent_server(thread, server).ok()?;
        let server = self.ready_agent_server(thread, server)?;
        let tool = server.find_tool(tool)?;
        Some((config.source, tool["name"].as_str()?.to_owned()))
    }

    pub(super) fn resolve_tool_resource_server(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        server: &str,
        tool: &str,
    ) -> Option<ToolResourceServer> {
        if server == super::legacy_connectors::NAME {
            return self.resolve_merged_resource_server(local_device, thread, tool);
        }
        let config = local_device.agent_server(thread, server).ok()?;
        let supports_resources = match self.ready_agent_server(thread, server) {
            Some(server) => server.supports_resources(),
            None => {
                let learned = local_device.connectors().learned(&config);
                learned.is_some_and(|its| its.hello["capabilities"]["resources"].is_object())
            }
        };
        Some(ToolResourceServer {
            config,
            scheme: None,
            supports_resources,
        })
    }

    pub(super) fn agent_server_supports_resources(
        &self,
        thread: ThreadId,
        config: &ServerConfig,
    ) -> Option<bool> {
        let servers = self.agent_servers.lock().unwrap();
        let its = servers.iter().filter(|((of, _), _)| *of == thread);
        let mut its = its.filter_map(|(_, cell)| cell.get());
        let server = its.find(|server| server.is_available && server.config == *config)?;
        Some(server.supports_resources())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_daemon_common::{mcp::Listed, mcp_servers::ServerLifetime};
    use meh_link::shared::McpServer;

    fn program(extension: &str) -> ServerConfig {
        ServerConfig {
            name: "browser".into(),
            source: ServerSource::Extension {
                id: extension.into(),
                mark: "1".into(),
            },
            server: McpServer::Command {
                command: "browser".into(),
                args: vec![],
                secrets: vec![],
            },
            runs: ServerLifetime::Thread,
        }
    }

    #[test]
    fn a_call_never_goes_to_another_extension_with_a_program_of_that_name() {
        let [first, second] = ["first", "second"].map(program);
        let target = ServerTarget::for_config(&first);
        assert!(target.matches_config(&first));
        assert!(!target.matches_config(&second));
        let recorded_before = ServerTarget {
            route_key: None,
            ..target
        };
        assert!(recorded_before.matches_config(&second));
    }

    #[test]
    fn what_a_thread_recorded_still_finds_its_server_once_an_extension_is_updated() {
        let tools = |extension: &str, mark: &str| ServerConfig {
            source: ServerSource::ExtensionTools {
                id: extension.parse().unwrap(),
                mark: mark.into(),
            },
            ..program(extension)
        };
        let updated = ServerConfig {
            source: ServerSource::Extension {
                id: "first".into(),
                mark: "2".into(),
            },
            ..program("first")
        };
        for (before, now, other) in [
            (program("first"), updated, program("first-two")),
            (
                tools("first", "1"),
                tools("first", "2"),
                tools("first-two", "1"),
            ),
        ] {
            for recorded in [before.identity(), before.leads()] {
                let target = ServerTarget {
                    name: before.name.clone(),
                    route_key: Some(recorded),
                };
                assert!(target.matches_config(&before), "{target:?}");
                assert!(target.matches_config(&now), "{target:?}");
                assert!(!target.matches_config(&other), "{target:?}");
            }
        }
    }

    #[test]
    fn a_definition_from_before_an_update_isnt_used_for_a_call() {
        let (config, definition) = (program("first"), json!({"name": "find"}));
        let call = |target| ToolCall {
            id: None,
            target,
            tool: Some(&definition),
            longest_name: usize::MAX,
            rewrite_result: None,
        };
        let target = ServerTarget::for_config(&config);
        assert!(call(&target).known_definition(&config).is_some());
        let updated = ServerConfig {
            source: ServerSource::Extension {
                id: "first".into(),
                mark: "2".into(),
            },
            ..config
        };
        assert!(target.matches_config(&updated));
        assert!(call(&target).known_definition(&updated).is_none());
    }

    #[test]
    fn a_server_without_tools_an_agent_can_see_still_tells_what_it_wants_known() {
        let app_only = json!({"name": "draw", "_meta": {"ui": {"visibility": ["app"]}}});
        let usual = json!({"name": "find"});
        for (tools, expected) in [
            (vec![], vec!["instructions"]),
            (vec![app_only], vec!["instructions"]),
            (vec![usual], vec!["find"]),
        ] {
            let listed = Listed {
                tools,
                fresh_for_ms: None,
                skills: None,
                events: None,
            };
            let config = program("first");
            let hello = json!({"instructions": "Look first.", "capabilities": {}});
            let found = ServerCapabilities::new(&config, &hello, listed, None);
            let server = AgentServer::build("browser", config, Ok(found), None);
            let response = server.list_tools_response();
            let names = response["tools"].as_array().unwrap().iter();
            let names: Vec<_> = names.map(|tool| tool["name"].as_str().unwrap()).collect();
            assert_eq!(names, expected);
        }
    }
}

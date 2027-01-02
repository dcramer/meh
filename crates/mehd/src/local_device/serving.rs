use super::{LocalDevice, leased_secrets::server_secrets_from};
use crate::{
    connector_cache::ConnectorCache,
    log_error,
    mcp_proxy::{
        self, ServerTarget, legacy_connectors::names::is_program_called, names::assign_server_names,
    },
    store::server_names::ServerNames,
};
use meh_daemon_common::{
    formatting::error_string,
    mcp::{Hidden, Refusal},
    mcp_servers::{self, ServerConfig},
    secrets::Hears,
};
use meh_link::{
    api::{ConnectorUse, ConnectorsThere, Lent, gateway_rpc::CopyOfSkill, tools::ConnectorTools},
    rpc::RpcError,
    servers::{InProcessServer, in_process_servers},
};
use meh_proto::id::{ConnectorId, ThreadId};
use std::sync::Arc;

const REMOVED: &str = "it was removed or changed since this agent started";
const PROGRAM_CHANGED: &str =
    "its program changed, so somebody has to agree to it again beside this thread";

impl LocalDevice {
    pub fn connectors(&self) -> &ConnectorCache {
        &self.0.connectors
    }

    pub fn servers(&self, thread: ThreadId) -> Vec<ServerConfig> {
        let Ok(target) = self.0.worker.target(thread) else {
            return vec![];
        };
        let state = self.state();
        let extensions = self.extensions(&state);
        let mut all = mcp_servers::servers_for(&state, target, extensions, self.tried(thread));
        if self.0.worker.is_sandboxed(thread).unwrap_or(true) {
            all.retain(ServerConfig::hides_secrets_from_thread);
        }
        all
    }

    fn find_server(
        &self,
        thread: ThreadId,
        name: &str,
        was_recorded: bool,
        is_it: impl Fn(&ServerConfig) -> bool,
    ) -> Result<ServerConfig, String> {
        let found = self.servers(thread).into_iter().find(&is_it);
        found.ok_or_else(|| {
            if self.0.trials.serves(thread, is_it) {
                PROGRAM_CHANGED.to_owned()
            } else if was_recorded {
                REMOVED.to_owned()
            } else {
                format!("this project has no server called {name}")
            }
        })
    }

    pub fn serves_as(
        &self,
        thread: ThreadId,
        target: &ServerTarget,
    ) -> Result<ServerConfig, String> {
        let was_recorded = target.route_key.is_some();
        self.find_server(thread, &target.name, was_recorded, |serving| {
            target.matches_config(serving)
        })
    }

    fn server_names(&self, thread: ThreadId) -> Result<ServerNames, String> {
        let names = self.0.worker.server_names(thread).map_err(error_string);
        log_error("couldn't read a thread's server names", names.clone());
        names
    }

    fn assign_server_names(&self, thread: ThreadId) -> Vec<String> {
        let mut servers = self.servers(thread);
        servers.retain(|serving| !self.lacks_something(serving));
        let prefixes = self.0.worker.connector_names(thread);
        let prefixes = log_error("couldn't read a thread's connectors", prefixes);
        let Ok(mut saved) = self.server_names(thread) else {
            return vec![];
        };
        let mut names = saved.clone();
        let assigned = assign_server_names(&servers, &prefixes.unwrap_or_default(), &mut names);
        if names != saved {
            let added = self.0.worker.add_server_names(thread, &names);
            saved = log_error("couldn't save a thread's server names", added).unwrap_or(saved);
        }
        let saved_name = |name: String| {
            let mut saved = saved.iter();
            saved.find_map(|(its, identity)| (names[&name] == *identity).then(|| its.clone()))
        };
        assigned.into_iter().filter_map(saved_name).collect()
    }

    pub fn agent_server_names(&self, thread: ThreadId) -> Vec<String> {
        let servers = self.servers(thread);
        let servers: Vec<_> = servers.iter().map(ServerConfig::identity).collect();
        let names = self.server_names(thread).unwrap_or_default().into_iter();
        let names = names.filter(|(_, identity)| servers.contains(identity));
        names.map(|(name, _)| name).collect()
    }

    pub fn agent_server(&self, thread: ThreadId, name: &str) -> Result<ServerConfig, String> {
        let names = self.server_names(thread)?;
        let identity = names.get(name);
        self.find_server(thread, name, identity.is_some(), |serving| match identity {
            Some(identity) => serving.is_known_as(identity),
            None => is_program_called(serving, name),
        })
    }

    pub fn serves(&self, thread: ThreadId, serving: &ServerConfig) -> bool {
        self.servers(thread).contains(serving)
    }

    pub fn mcp_servers(&self, thread: ThreadId) -> Vec<String> {
        let in_process = in_process_servers()
            .filter(|server| match server {
                InProcessServer::Spaces => self.space_for(thread).is_some(),
                InProcessServer::Artifacts => self.0.worker.target(thread).is_ok(),
                InProcessServer::Automations => {
                    let state = self.state();
                    if !state.advanced.automations {
                        false
                    } else if let Ok(local) = self.0.worker.local(thread)
                        && local.automation.is_some()
                    {
                        local.is_unattended_now()
                    } else {
                        self.space_for(thread).is_some()
                            && self
                                .0
                                .worker
                                .summary(thread)
                                .is_ok_and(|summary| summary.parent.is_none())
                    }
                }
            })
            .map(|server| server.name().to_owned());
        in_process.chain(self.assign_server_names(thread)).collect()
    }

    pub fn mcp_server(
        &self,
        thread: ThreadId,
        target: &ServerTarget,
    ) -> Result<mcp_proxy::ServerSetup, Refusal> {
        let config = self.serves_as(thread, target)?;
        let (secrets, token, signed_in_ms) = self.credentials_for_server(&config)?;
        let local = self.0.worker.local(thread).map_err(error_string)?;
        Ok(mcp_proxy::ServerSetup {
            config,
            secrets,
            token,
            signed_in_ms,
            folder: self.0.worker.habitat_of(thread, &local).work_dir(),
            port: local.port,
        })
    }

    fn all_on_this_device(&self) -> Vec<ServerConfig> {
        let held = self.0.held.lock().unwrap();
        let connectors = held.settings.state().connectors.iter();
        let connectors =
            connectors.map(|(id, connector)| ServerConfig::from_connector(*id, connector));
        let extensions = self.extensions(held.settings.state());
        let tried = self.0.trials.all_serving();
        connectors
            .filter(|serving| !serving.runs_through_gateway())
            .chain(extensions)
            .chain(tried)
            .collect()
    }

    pub fn tell_connectors(&self) {
        let used = self.0.connectors.used(&self.all_on_this_device());
        let heard = self.0.connectors.heard();
        self.set_info(|info| info.connectors = ConnectorsThere { used, heard });
    }

    pub fn hears_of_a_sign_in(&self, connector: ConnectorId) -> Hears {
        let local_device = Arc::downgrade(&self.0);
        Arc::new(move |said| {
            if let Some(local_device) = local_device.upgrade().map(LocalDevice)
                && local_device.connectors().hears(connector, said)
            {
                local_device.tell_connectors();
            }
        })
    }

    pub(super) fn describe_what_was_saved(&self) {
        let mut all = self.all_on_this_device();
        all.retain(|serving| self.connectors().has_saved_what_to_describe(serving));
        if all.is_empty() {
            return;
        }
        let lent = self.0.lent_keys.snapshot();
        let hidden = |serving: ServerConfig| {
            let (secrets, token) = server_secrets_from(&serving, &lent).ok()?;
            let hidden = Hidden::new(secrets.values(), token.as_ref());
            Some((serving, hidden))
        };
        let ready: Vec<_> = all.into_iter().filter_map(hidden).collect();
        if ready.is_empty() {
            return;
        }
        let local_device = self.clone();
        meh_telemetry::blocking(move || {
            let mut has_news = false;
            for (serving, hidden) in ready {
                has_news |= local_device
                    .connectors()
                    .describe_what_was_saved(&serving, &hidden);
            }
            if has_news {
                local_device.tell_connectors();
            }
        });
    }

    fn set_up_by_itself(
        &self,
        id: ConnectorId,
        lent: &Lent,
    ) -> Result<mcp_proxy::ServerSetup, String> {
        let found = self.state().connectors.get(&id).cloned();
        let connector = found.ok_or("that connector was removed")?;
        let config = ServerConfig::from_connector(id, &connector);
        let (secrets, token) = server_secrets_from(&config, lent)?;
        let folder = match connector.used_in.only_for() {
            Some(project) => {
                let held = self.0.held.lock().unwrap();
                let folder = held.checkouts.of(project).cloned();
                folder.ok_or("this device doesn't have its project")?
            }
            None => self.0.user.clone(),
        };
        Ok(mcp_proxy::ServerSetup {
            config,
            secrets,
            token,
            signed_in_ms: None,
            folder,
            port: None,
        })
    }

    pub(super) async fn look_at_connector(
        &self,
        id: ConnectorId,
        lent: Lent,
    ) -> Result<ConnectorUse, String> {
        let setup = self.set_up_by_itself(id, &lent)?;
        let used = self
            .0
            .mcp_proxy
            .refresh_connector_status(self, &setup)
            .await;
        self.tell_connectors();
        used
    }

    pub(super) async fn copy_of_a_skill(&self, asked: CopyOfSkill) -> Result<String, RpcError> {
        let setup = self.set_up_by_itself(asked.connector, &asked.lent)?;
        mcp_proxy::copy_of_a_skill(self, &setup, &asked).await
    }

    pub(super) fn describe_connector(&self, id: ConnectorId) -> Result<ConnectorTools, String> {
        let found = self.state().connectors.get(&id).cloned();
        let connector = found.ok_or("that connector was removed")?;
        let serving = ServerConfig::from_connector(id, &connector);
        let described = self.connectors().described(&serving);
        described.ok_or_else(|| "nobody has looked at its tools here".into())
    }

    pub(super) fn forgets_removed_servers(&self) {
        self.0.connectors.keep_only(&self.all_on_this_device());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_worker;
    use meh_daemon_common::{mcp::Listed, secrets::connector_secret};
    use meh_link::shared::{Connector, McpServer, ProjectScope, State};

    #[tokio::test]
    async fn saved_tools_are_described_once_their_keys_are_here_and_nothing_starts() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let (id, started) = (ConnectorId::made_at(1), folder.join("started"));
        let connector = Connector {
            name: "Notes".into(),
            server: McpServer::Command {
                command: "touch".into(),
                args: vec![started.display().to_string()],
                secrets: vec!["NOTES_KEY".into()],
            },
            used_in: ProjectScope::default(),
        };
        let serving = ServerConfig::from_connector(id, &connector);
        let hello = serde_json::json!({});
        let tool = serde_json::json!({"name": "find", "description": "As ntn-secret-1"});
        let listed = Listed {
            tools: vec![tool],
            fresh_for_ms: None,
            skills: None,
            events: None,
        };
        let connectors = local_device.connectors();
        connectors.learn(&serving, &hello, listed, &Hidden::default());
        connectors.forget_descriptions();
        let state = State {
            connectors: [(id, connector)].into(),
            ..State::default()
        };
        local_device.set_state(state);
        assert!(connectors.has_saved_what_to_describe(&serving));

        let key = (connector_secret(id, "NOTES_KEY"), "ntn-secret-1".into());
        local_device.set_lent_keys_for_test([key].into());
        local_device.describe_what_was_saved();
        let told = async || local_device.info().connectors.used.get(&id).cloned();
        let is_described =
            |its: &Option<ConnectorUse>| its.as_ref().is_some_and(|its| !its.described.is_empty());
        meh_testing::until(told, is_described).await;
        let described = connectors.described(&serving).unwrap();
        assert_eq!(described.tools[0].about, "As •••");
        assert!(!started.exists());
    }
}

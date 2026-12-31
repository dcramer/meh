use super::{InstalledExtension, Package, Server, Service, ours_in};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtensionCapabilities {
    pub agent: bool,
    pub provider: bool,
    pub tools: Option<ToolServer>,
    pub screens: bool,
    pub panel: bool,
    pub artifact: bool,
    pub page: bool,
    pub page_of_account: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub widgets: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hosted_tools: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolServer {
    pub server: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

impl ExtensionCapabilities {
    pub fn is_nothing(&self) -> bool {
        *self == Self::default()
    }
}

impl ExtensionCapabilities {
    fn of(manifest: &str, tools: Option<ToolServer>) -> Self {
        let Ok(ours) = ours_in(manifest) else {
            return Self {
                tools,
                ..Self::default()
            };
        };
        Self {
            agent: ours.agent.is_some(),
            provider: ours.provider.is_some(),
            tools,
            screens: ours.server.screens.is_some(),
            panel: ours.panel.is_some(),
            artifact: ours.artifact.is_some(),
            page: ours.has_any_project_page(),
            page_of_account: ours.has_any_account_page(),
            widgets: !ours.widgets.is_empty(),
            hosted_tools: !ours.tools.is_empty(),
        }
    }
}

impl ToolServer {
    fn at(service: Service) -> Self {
        Self {
            host: Some(service.host().to_owned()),
            server: service.name,
        }
    }

    fn of_a_program(server: String) -> Self {
        Self { server, host: None }
    }
}

impl Package {
    pub fn brings(&self) -> ExtensionCapabilities {
        let server = self.server().ok().flatten();
        let tools = server.map(|server| match server {
            Server::Program(it) => ToolServer::of_a_program(it.name),
            Server::Service(it) => ToolServer::at(it),
        });
        ExtensionCapabilities::of(&self.manifest, tools)
    }
}

impl InstalledExtension {
    pub fn brings(&self) -> ExtensionCapabilities {
        let service = self.service.clone().map(ToolServer::at);
        let program = || Some(ToolServer::of_a_program(self.program.clone()?.name));
        ExtensionCapabilities::of(&self.manifest, service.or_else(program))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::{API, SERVERS};
    use serde_json::json;

    #[test]
    fn what_one_brings_is_read_from_its_files_and_not_from_what_it_says() {
        let its = |ours: serde_json::Value| {
            let manifest = json!({"extensions": {"tools.meh": ours}});
            Package::new(manifest.to_string(), "")
        };
        let part = json!({"name": "Toy", "icon": "box"});
        let mut it = its(json!({"api": API, "server": {"screens": part}, "extra": ["fly"]}));
        assert!(it.brings().tools.is_none() && it.brings().screens);
        let servers = json!({"mcpServers": {"toy": {"command": "node"}}});
        it.files
            .insert(SERVERS.to_owned(), servers.to_string().into());
        let server = "toy".to_owned();
        let all = ExtensionCapabilities {
            agent: false,
            provider: false,
            tools: Some(ToolServer { server, host: None }),
            screens: true,
            panel: false,
            artifact: false,
            page: false,
            page_of_account: false,
            widgets: false,
            hosted_tools: false,
        };
        assert_eq!(it.brings(), all);
        assert_eq!(InstalledExtension::without_files(&it).brings(), all);
        let service = json!({"type": "http", "url": "https://mcp.acme.dev/mcp"});
        let servers = json!({"mcpServers": {"acme": service}}).to_string();
        it.files.insert(SERVERS.to_owned(), servers.into());
        let host = it.brings().tools.and_then(|its| its.host);
        assert_eq!(host.as_deref(), Some("mcp.acme.dev"));
        assert_eq!(InstalledExtension::without_files(&it).brings(), it.brings());
        assert!(its(json!({"api": API, "panel": part})).brings().panel);
        assert!(its(json!({"api": API, "page": part})).brings().page);
        let page = json!({"name": "Toy", "of": "account"});
        let brings = its(json!({"api": API, "page": page})).brings();
        assert!(brings.page_of_account && !brings.page);
        assert_eq!(
            Package::new("{", "").brings(),
            ExtensionCapabilities::default()
        );
    }
}

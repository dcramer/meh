pub mod capabilities;
pub mod connection_status;
pub mod server_names;
pub mod skill_sources;
pub mod tool_summaries;

pub use capabilities::{CachedEra, ServerCapabilities};
pub use connection_status::ConnectionStatus;
pub use tool_summaries::ToolSummaries;

use crate::{
    mcp::{BEARER, Cause, Refusal, Token},
    secrets::{connector_secret, server_secrets, sign_in},
};
use meh_link::{
    servers::{beside_ours, plain_name},
    shared::{Connector, McpServer, State, ToolOwner},
};
use meh_proto::{
    extension::{ExtensionId, Package, ours_in},
    id::{ConnectorId, ThreadId},
    thread::ThreadTarget,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ServerSource {
    Connector(ConnectorId),
    Extension {
        id: Arc<str>,
        mark: Arc<str>,
    },
    Service {
        id: ExtensionId,
        installation: Arc<str>,
        word: Option<Arc<str>>,
    },
    ExtensionTools {
        id: ExtensionId,
        mark: Arc<str>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerLifetime {
    Thread,
    Device,
}

impl ServerLifetime {
    pub fn slot(self, thread: ThreadId, extension: &str) -> String {
        let kind = match self {
            Self::Thread => "e",
            Self::Device => "d",
        };
        format!("{kind}:{thread}:{extension}")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerConfig {
    pub name: String,
    pub source: ServerSource,
    pub server: McpServer,
    pub runs: ServerLifetime,
}

pub type ServerSecrets = (BTreeMap<String, String>, Option<Token>);

pub fn servers_for(
    state: &State,
    target: impl Into<ThreadTarget>,
    extensions: Vec<ServerConfig>,
    tried: Option<ServerConfig>,
) -> Vec<ServerConfig> {
    let target = target.into();
    if state.group_of(target).is_none() {
        return vec![];
    }
    let connectors = state.connectors_for(target).into_iter();
    let connectors = connectors
        .filter_map(|id| Some(ServerConfig::from_connector(id, state.connectors.get(&id)?)));
    let is_tried = |kept: &ServerConfig| {
        let tried = tried.as_ref();
        tried.is_some_and(|tried| tried.source.is_a_version_of(&kept.source))
    };
    let mut kept = extensions;
    kept.retain(|kept| !is_tried(kept) && is_used_in(state, target, kept));
    let services = services_for(state, target)
        .filter(|service| has_its_account(state, service) && !is_tried(service));
    let services: Vec<_> = services.collect();
    let hosted_tools: Vec<_> = extension_tools_for(state, target)
        .filter(|its| !is_tried(its))
        .collect();
    let mut taken = BTreeSet::new();
    let programs = tried.into_iter().chain(kept);
    let programs = programs.filter(|serving| taken.insert(serving.name.clone()));
    connectors
        .chain(programs)
        .chain(services)
        .chain(hosted_tools)
        .collect()
}

pub fn enabled_services(state: &State) -> impl Iterator<Item = ServerConfig> {
    let kept = state.extensions.keys().filter(|id| state.has_on(id));
    kept.filter_map(|id| ServerConfig::from_service(state, id.parse().ok()?))
}

pub fn services_for(state: &State, target: ThreadTarget) -> impl Iterator<Item = ServerConfig> {
    enabled_services(state).filter(move |service| is_used_in(state, target, service))
}

pub fn enabled_extension_tools(state: &State) -> impl Iterator<Item = ServerConfig> {
    let kept = state.extensions.keys().filter(|id| state.has_on(id));
    kept.filter_map(|id| ServerConfig::from_extension_tools(state, id.parse().ok()?))
}

pub fn extension_tools_for(
    state: &State,
    target: ThreadTarget,
) -> impl Iterator<Item = ServerConfig> {
    enabled_extension_tools(state).filter(move |tools| is_used_in(state, target, tools))
}

fn is_used_in(state: &State, target: ThreadTarget, serving: &ServerConfig) -> bool {
    let its = serving.source.extension();
    its.is_none_or(|id| state.uses(target, id))
}

fn has_its_account(state: &State, service: &ServerConfig) -> bool {
    let id = service.whose().and_then(|whose| whose.extension());
    !service.signs_in() || id.is_some_and(|id| state.is_signed_in(id))
}

pub fn extension_servers(in_use: &BTreeMap<String, Package>) -> Vec<ServerConfig> {
    let all = in_use
        .iter()
        .filter(|(id, _)| id.parse::<ExtensionId>().is_ok());
    all.filter_map(|(id, package)| ServerConfig::from_extension(id, package).ok()?)
        .collect()
}

impl ServerSource {
    pub fn is_a_version_of(&self, other: &Self) -> bool {
        self.extension().is_some() && self.extension() == other.extension()
    }

    pub fn extension(&self) -> Option<&str> {
        match self {
            Self::Connector(_) => None,
            Self::Extension { id, .. } => Some(id),
            Self::Service { id, .. } | Self::ExtensionTools { id, .. } => Some(id.as_str()),
        }
    }
}

impl ServerConfig {
    pub fn from_extension(id: &str, package: &Package) -> Result<Option<Self>, String> {
        let needs = ours_in(&package.manifest)?.server.platform;
        if let Some(needs) = needs.filter(|needs| !needs.fits(std::env::consts::OS)) {
            return Err(format!("{}, and this device isn't one", needs.words()));
        }
        let runs = match package.runs_on_the_device() {
            true => ServerLifetime::Device,
            false => ServerLifetime::Thread,
        };
        Ok(package.program()?.map(|program| Self {
            name: beside_ours(&program.name),
            source: ServerSource::Extension {
                id: id.into(),
                mark: package.mark().into(),
            },
            server: McpServer::Command {
                command: program.command,
                args: program.args,
                secrets: vec![],
            },
            runs,
        }))
    }

    pub fn from_service(state: &State, id: ExtensionId) -> Option<Self> {
        let kept = state.extensions.get(id.as_str())?;
        let service = kept.service.as_ref()?;
        let account = kept.account();
        let word = account
            .as_ref()
            .and_then(|its| its.word_for(service.host()));
        let installation = state.installation(id.as_str()).unwrap_or_default();
        Some(Self {
            name: plain_name(&service.name),
            source: ServerSource::Service {
                id,
                installation: installation.into(),
                word: word.map(Arc::from),
            },
            server: McpServer::Http {
                url: service.url.clone(),
                secrets: BTreeMap::new(),
                sign_in: word.is_some(),
            },
            runs: ServerLifetime::Thread,
        })
    }

    pub fn from_extension_tools(state: &State, id: ExtensionId) -> Option<Self> {
        let kept = state.extensions.get(id.as_str())?;
        let ours = ours_in(&kept.manifest).ok()?;
        if ours.tools.is_empty() {
            return None;
        }
        let name = state.extension_name(id.as_str());
        Some(Self {
            name: plain_name(&name),
            source: ServerSource::ExtensionTools {
                id,
                mark: kept.mark.as_str().into(),
            },
            server: McpServer::Http {
                url: String::new(),
                secrets: BTreeMap::new(),
                sign_in: false,
            },
            runs: ServerLifetime::Thread,
        })
    }

    pub fn from_connector(id: ConnectorId, connector: &Connector) -> Self {
        Self {
            name: plain_name(&connector.name),
            source: ServerSource::Connector(id),
            server: connector.server.clone(),
            runs: ServerLifetime::Thread,
        }
    }

    pub fn is_remote(&self) -> bool {
        matches!(self.server, McpServer::Http { .. })
    }

    pub fn signs_in(&self) -> bool {
        matches!(self.server, McpServer::Http { sign_in: true, .. })
    }

    pub fn settings(&self) -> &'static str {
        match self.source {
            ServerSource::Connector(_) => "Settings > Connectors",
            ServerSource::Extension { .. }
            | ServerSource::Service { .. }
            | ServerSource::ExtensionTools { .. } => "Settings > Extensions",
        }
    }

    pub fn connector_id(&self) -> Option<ConnectorId> {
        match self.source {
            ServerSource::Connector(id) => Some(id),
            _ => None,
        }
    }

    pub fn whose(&self) -> Option<ToolOwner> {
        match &self.source {
            ServerSource::Connector(id) => Some((*id).into()),
            ServerSource::Service { id, .. } => Some((*id).into()),
            ServerSource::Extension { .. } | ServerSource::ExtensionTools { .. } => None,
        }
    }

    pub fn runs_through_gateway(&self) -> bool {
        matches!(self.source, ServerSource::ExtensionTools { .. })
            || !self.server.is_on_the_device()
    }

    pub fn hides_secrets_from_thread(&self) -> bool {
        matches!(self.source, ServerSource::ExtensionTools { .. })
            || self.is_remote()
            || server_secrets(&self.server).is_empty()
    }

    pub fn is_sign_in_error(&self, why: &Refusal) -> bool {
        self.signs_in() && why.cause == Cause::NotLetIn
    }

    pub fn secrets(&self, held: impl Fn(&str) -> Option<String>) -> Result<ServerSecrets, Refusal> {
        let (name, settings) = (&self.name, self.settings());
        let mut secrets = BTreeMap::new();
        for (to, secret) in server_secrets(&self.server) {
            let kept = match self.source {
                ServerSource::Connector(id) => connector_secret(id, &secret),
                ServerSource::Extension { .. }
                | ServerSource::Service { .. }
                | ServerSource::ExtensionTools { .. } => continue,
            };
            let missing = || format!("{secret} isn't set. Set it in {settings}");
            secrets.insert(to, held(&kept).ok_or_else(missing)?);
        }
        let word = match &self.source {
            ServerSource::Connector(_) if self.signs_in() => Some(BEARER),
            ServerSource::Service { word, .. } => word.as_deref(),
            _ => None,
        };
        let token = match word.zip(self.whose()) {
            Some((word, whose)) => {
                let missing = || Refusal::not_let_in(format!("sign in to {name} in {settings}"));
                let value = held(&sign_in(whose)).ok_or_else(missing)?;
                let word = word.to_owned();
                Some(Token { word, value })
            }
            None => None,
        };
        Ok((secrets, token))
    }

    fn source_key(&self) -> String {
        match &self.source {
            ServerSource::Connector(id) => format!("connector/{id}"),
            ServerSource::Extension { id, mark } => format!("extension/{id}/{mark}"),
            ServerSource::Service {
                id, installation, ..
            } => format!("service/{id}/{installation}"),
            ServerSource::ExtensionTools { id, mark } => format!("extension-tools/{id}/{mark}"),
        }
    }

    pub fn leads(&self) -> String {
        format!("{}/{}", self.source_key(), self.server.mark())
    }

    pub fn identity(&self) -> String {
        match &self.source {
            ServerSource::Connector(_) | ServerSource::Service { .. } => self.leads(),
            ServerSource::Extension { id, .. } => format!("extension/{id}"),
            ServerSource::ExtensionTools { id, .. } => format!("extension-tools/{id}"),
        }
    }

    pub fn is_known_as(&self, recorded: &str) -> bool {
        let rest = recorded.strip_prefix(&self.identity());
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }

    pub fn is_at_the_address_of(&self, other: &Self) -> bool {
        match (&self.server, &other.server) {
            (McpServer::Http { url, .. }, McpServer::Http { url: its, .. }) => url == its,
            (its, other) => its == other,
        }
    }

    pub fn key(&self) -> String {
        let source = self.source_key();
        let server = serde_json::to_vec(&self.server).unwrap_or_default();
        let hash = Sha256::digest(server);
        let hash: String = hash[..8].iter().map(|byte| format!("{byte:02x}")).collect();
        format!("{source}/{hash}")
    }
}

use meh_daemon_common::mcp_servers::{ServerConfig, servers_for};
use meh_link::{servers::plain_name, shared::State as Settings};
use meh_proto::{extension::Package, thread::ThreadTarget};
use std::collections::BTreeSet;

pub fn without_services(settings: &mut Settings) {
    let all = settings.clone();
    let mut hidden = BTreeSet::new();
    let projects = settings.projects.iter_mut();
    let projects = projects.map(|(id, its)| (ThreadTarget::from(*id), &mut its.connectors));
    let chats = settings.chats.iter_mut();
    let chats = chats.map(|(id, its)| (ThreadTarget::from(*id), &mut its.connectors));
    for (target, its_connectors) in projects.chain(chats) {
        let served = servers_for(&all, target, vec![], None);
        let (services, there): (Vec<_>, Vec<_>) = served
            .into_iter()
            .partition(ServerConfig::runs_through_gateway);
        let connectors = there.iter().filter_map(ServerConfig::connector_id);
        *its_connectors = connectors.collect();
        let taken = services
            .into_iter()
            .filter(|its| its.connector_id().is_some());
        hidden.extend(taken.map(|its| its.name));
    }
    settings
        .connectors
        .retain(|_, connector| connector.server.is_on_the_device());
    let takes_a_hidden_name = |package: &Package| {
        let program = package.program().ok().flatten();
        program.is_some_and(|program| hidden.contains(&plain_name(&program.name)))
    };
    let hides = all.extensions.iter().filter_map(|(id, kept)| {
        let package = kept.package()?;
        takes_a_hidden_name(&package).then(|| id.clone())
    });
    settings.extensions_off.extend(hides);
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::{ChatRoom, Connector, LegacyScope, McpServer, Project};
    use meh_proto::id::{ChatId, ConnectorId, ProjectId};

    fn service() -> McpServer {
        McpServer::Http {
            url: "https://mcp.acme.dev/mcp".into(),
            secrets: Default::default(),
            sign_in: true,
        }
    }

    fn command() -> McpServer {
        McpServer::Command {
            command: "notes".into(),
            args: vec![],
            secrets: vec![],
        }
    }

    #[test]
    fn a_device_that_cant_ask_the_gateway_hears_of_no_service_and_nothing_takes_its_name() {
        let (project, chat) = (ProjectId::made_at(1), ChatId::made_at(1));
        let [tracker, everyones, notes, wiki] = [1, 2, 3, 4].map(ConnectorId::made_at);
        let named = |name: &str, server, is_for: LegacyScope| Connector {
            name: name.into(),
            server,
            used_in: is_for.into(),
        };
        let mut settings = Settings {
            connectors: [
                (
                    tracker,
                    named("tracker", service(), LegacyScope::Project(project)),
                ),
                (everyones, named("tracker", command(), LegacyScope::Every)),
                (notes, named("notes", command(), LegacyScope::Every)),
                (wiki, named("wiki", service(), LegacyScope::Every)),
            ]
            .into(),
            projects: [(project, Project::default())].into(),
            chats: [(chat, ChatRoom::default())].into(),
            ..Settings::default()
        };
        settings.share_connectors();
        without_services(&mut settings);
        let left = servers_for(&settings, project, vec![], None);
        let left: Vec<_> = left.iter().map(|its| &*its.name).collect();
        assert_eq!(left, ["notes"]);
        assert!(!settings.connectors.contains_key(&tracker));
        assert_eq!(settings.chats[&chat].connectors, [everyones, notes].into());
    }
}

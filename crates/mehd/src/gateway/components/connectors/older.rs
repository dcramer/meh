use crate::{
    connectors::{Serving, serving},
    proxy::plain_name,
};
use meh_link::shared::State as Settings;
use meh_proto::extension::Package;
use std::collections::BTreeSet;

pub fn without_services(settings: &mut Settings) {
    let all = settings.clone();
    let mut hidden = BTreeSet::new();
    for (id, project) in &mut settings.projects {
        let served = serving(&all, *id, vec![], None);
        let (services, there): (Vec<_>, Vec<_>) =
            served.into_iter().partition(Serving::is_a_service);
        let connectors = there.iter().filter_map(Serving::connector_id);
        project.connectors = connectors.collect();
        project.servers.retain(|name, server| {
            let own = Serving::own(*id, name, server);
            there.contains(&own)
        });
        hidden.extend(services.into_iter().map(|its| its.name));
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
    use meh_link::shared::{Connector, McpServer, Project};
    use meh_proto::id::{ConnectorId, ProjectId};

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
        let project = ProjectId::made_at(1);
        let [tracker, another, notes] = [1, 2, 3].map(ConnectorId::made_at);
        let named = |name: &str, server| Connector {
            name: name.into(),
            server,
            group: None,
        };
        let own = [
            ("tracker", command()),
            ("docs", service()),
            ("build", command()),
        ];
        let mut settings = Settings {
            connectors: [
                (tracker, named("tracker", service())),
                (another, named("tracker", command())),
                (notes, named("notes", command())),
            ]
            .into(),
            projects: [(
                project,
                Project {
                    connectors: [tracker, another, notes].into(),
                    servers: own.map(|(name, server)| (name.to_owned(), server)).into(),
                    ..Project::default()
                },
            )]
            .into(),
            ..Settings::default()
        };
        without_services(&mut settings);
        let left = serving(&settings, project, vec![], None);
        let left: Vec<_> = left.iter().map(|its| &*its.name).collect();
        assert_eq!(left, ["notes", "build"]);
        assert!(!settings.connectors.contains_key(&tracker));
    }
}

use crate::{servers, words};
use meh_link::{
    api::{ConnectorUse, FoundServer, Index},
    shared::{Connector, McpServer},
};
use meh_proto::id::{ConnectorId, DeviceId};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: ConnectorId,
    pub name: String,
    pub kind: &'static str,
    pub about: String,
    pub cost: Option<String>,
    pub calls: Option<String>,
    pub tools: Vec<String>,
    pub problems: Vec<String>,
    pub wants_sign_in: bool,
}

pub fn rows(index: &Index) -> Vec<Row> {
    let connectors = index.state.connectors.iter();
    let mut rows: Vec<_> = connectors.map(|(id, it)| row(index, *id, it)).collect();
    rows.sort_by_key(|row| row.name.to_lowercase());
    rows
}

fn row(index: &Index, id: ConnectorId, connector: &Connector) -> Row {
    let uses: Vec<(DeviceId, &ConnectorUse)> = index
        .workers
        .iter()
        .filter_map(|(worker, info)| Some((*worker, info.connectors.get(&id)?)))
        .collect();
    let newest = uses
        .iter()
        .map(|(_, its)| *its)
        .filter(|its| !its.tools.is_empty())
        .max_by_key(|its| its.looked_ms);
    let calls: u64 = uses.iter().map(|(_, its)| its.calls_this_week).sum();
    let problems = problems(index, &uses);
    let is_refused = uses.iter().any(|(_, its)| its.was_not_let_in());
    let (entrance, wants_sign_in) = entrance(index, id, connector, is_refused);
    Row {
        id,
        name: connector.name.clone(),
        kind: match connector.server {
            McpServer::Http { .. } => "remote",
            McpServer::Command { .. } => "command",
        },
        about: format!("{entrance} {}", on(index, id)),
        cost: newest.map(|its| {
            format!(
                "{}, {} tokens of definitions",
                words::count(its.tools.len() as u64, "tool"),
                words::tokens(its.tokens)
            )
        }),
        calls: (newest.is_some() || calls > 0).then(|| match calls {
            0 => "Not called this week".to_owned(),
            1 => "Called once this week".to_owned(),
            _ => format!("Called {calls} times this week"),
        }),
        tools: newest.map(|its| its.tools.clone()).unwrap_or_default(),
        problems,
        wants_sign_in,
    }
}

fn entrance(
    index: &Index,
    id: ConnectorId,
    connector: &Connector,
    is_refused: bool,
) -> (String, bool) {
    match &connector.server {
        server @ McpServer::Command { .. } => {
            let runs = servers::runs(server);
            (
                format!("{runs}, started per thread when first used."),
                false,
            )
        }
        McpServer::Http { sign_in: true, .. } => match index.sign_ins.get(&id) {
            None => ("Not signed in.".into(), true),
            Some(its) if its.is_over => ("Its sign-in has ended.".into(), true),
            Some(its) => match &its.who {
                Some(who) => (format!("Signed in as {who}."), false),
                None => ("Signed in.".into(), false),
            },
        },
        McpServer::Http { secrets, .. } if !secrets.is_empty() => ("With a key.".into(), false),
        McpServer::Http { .. } => ("Without a key or a sign-in.".into(), is_refused),
    }
}

fn on(index: &Index, id: ConnectorId) -> String {
    let projects = index.state.projects.values();
    let mut names: Vec<_> = projects
        .filter(|project| project.connectors.contains(&id))
        .map(|project| project.name.clone())
        .collect();
    names.sort();
    if names.is_empty() {
        "Not on in any project.".to_owned()
    } else {
        format!("On in {}.", words::all(&names))
    }
}

fn problems(index: &Index, uses: &[(DeviceId, &ConnectorUse)]) -> Vec<String> {
    let mut said: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (worker, its) in uses {
        if let Some(problem) = &its.problem {
            let device = index.state.devices.get(worker);
            let name = device.map_or_else(String::new, |device| device.name.clone());
            said.entry(problem).or_default().push(name);
        }
    }
    let is_only_computer = index.workers.len() < 2;
    said.into_iter()
        .map(|(problem, names)| match is_only_computer {
            true => problem.to_owned(),
            false => format!("on {}, {problem}", words::all(&names)),
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub worker: DeviceId,
    pub is: FoundServer,
    pub about: String,
    pub import: String,
}

pub fn to_import(index: &Index, found: &BTreeMap<DeviceId, Vec<FoundServer>>) -> Vec<Found> {
    let mut seen: Vec<&McpServer> = index
        .state
        .connectors
        .values()
        .map(|connector| &connector.server)
        .collect();
    let mut all = vec![];
    for (worker, its) in found {
        for is in its {
            if seen
                .iter()
                .any(|server| servers::is_same(server, &is.server))
            {
                continue;
            }
            seen.push(&is.server);
            all.push(describe(index, *worker, is));
        }
    }
    all
}

fn describe(index: &Index, worker: DeviceId, is: &FoundServer) -> Found {
    let kind = match is.server {
        McpServer::Command { .. } => "a command",
        McpServer::Http { .. } => "remote",
    };
    let project = is
        .project
        .and_then(|project| index.state.projects.get(&project))
        .map(|project| project.name.clone());
    let device = index.state.devices.get(&worker);
    let place = match (&project, device) {
        (Some(project), _) => format!("{} in {project}", is.from),
        (None, Some(device)) => format!("{} on {}", is.from, device.name),
        (None, None) => is.from.clone(),
    };
    Found {
        worker,
        is: is.clone(),
        about: format!("{kind}, in {place}"),
        import: project.map_or_else(
            || "Import".to_owned(),
            |project| format!("Import to {project}"),
        ),
    }
}

pub fn free_name(index: &Index, name: &str) -> String {
    let connectors = index.state.connectors.values();
    let taken: BTreeSet<_> = connectors.map(|it| it.name.to_lowercase()).collect();
    servers::free_name(name, |name| taken.contains(&name.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{ConnectorSignIn, WorkerInfo},
        shared::Project,
    };
    use meh_proto::id::ProjectId;

    fn remote(sign_in: bool) -> McpServer {
        McpServer::Http {
            url: "https://mcp.linear.app/mcp".into(),
            secrets: BTreeMap::new(),
            sign_in,
        }
    }

    fn with(server: McpServer) -> (Index, ConnectorId) {
        let (mut index, id) = (Index::default(), ConnectorId::made_at(1));
        let name = "Linear".to_owned();
        let connector = Connector { name, server };
        index.state.connectors.insert(id, connector);
        (index, id)
    }

    fn uses(tools: &[&str], calls_this_week: u64, problem: Option<&str>) -> ConnectorUse {
        ConnectorUse {
            tools: tools.iter().map(ToString::to_string).collect(),
            tokens: 6_200,
            looked_ms: tools.len() as u64,
            calls_this_week,
            problem: problem.map(str::to_owned),
        }
    }

    fn on_a_computer(index: &mut Index, id: ConnectorId, its: ConnectorUse) {
        let connectors = [(id, its)].into();
        let info = WorkerInfo {
            connectors,
            ..WorkerInfo::default()
        };
        index.workers.insert(DeviceId::made_at(1), info);
    }

    #[test]
    fn a_connector_says_who_it_is_where_it_is_on_and_what_it_costs() {
        let (mut index, id) = with(remote(true));
        assert_eq!(
            rows(&index)[0].about,
            "Not signed in. Not on in any project."
        );
        assert!(rows(&index)[0].wants_sign_in);

        let who = Some("dana@acme.dev".to_owned());
        let sign_in = ConnectorSignIn {
            who,
            is_over: false,
        };
        index.sign_ins.insert(id, sign_in);
        for name in ["web-app", "api-server"] {
            let project = Project {
                name: name.into(),
                connectors: [id].into(),
                ..Project::default()
            };
            index.state.projects.insert(ProjectId::made_at(1), project);
        }
        on_a_computer(&mut index, id, uses(&["find", "make"], 20, None));
        on_a_computer(&mut index, id, uses(&["find"], 21, None));
        let row = &rows(&index)[0];
        assert_eq!(
            row.about,
            "Signed in as dana@acme.dev. On in api-server and web-app."
        );
        assert_eq!(
            row.cost.as_deref(),
            Some("2 tools, 6k tokens of definitions")
        );
        assert_eq!(row.calls.as_deref(), Some("Called 41 times this week"));
        assert!(!row.wants_sign_in);

        index.sign_ins.get_mut(&id).unwrap().is_over = true;
        assert!(rows(&index)[0].wants_sign_in);
    }

    #[test]
    fn one_that_refuses_offers_a_sign_in_unless_it_has_a_key() {
        let (mut index, id) = with(remote(false));
        assert!(!rows(&index)[0].wants_sign_in);
        on_a_computer(&mut index, id, uses(&[], 0, Some("couldn't reach it")));
        assert_eq!(rows(&index)[0].problems, ["couldn't reach it"]);
        assert!(!rows(&index)[0].wants_sign_in);
        let refused = Some(ConnectorUse::NOT_LET_IN);
        on_a_computer(&mut index, id, uses(&[], 0, refused));
        let row = &rows(&index)[0];
        assert!(row.wants_sign_in);
        assert_eq!((&row.cost, &row.calls), (&None, &None));

        let (mut index, id) = with(McpServer::Http {
            url: "https://mcp.linear.app/mcp".into(),
            secrets: [("Authorization".into(), "Linear Authorization".into())].into(),
            sign_in: false,
        });
        on_a_computer(&mut index, id, uses(&[], 0, refused));
        assert!(!rows(&index)[0].wants_sign_in);
    }

    #[test]
    fn what_is_found_is_offered_once_and_not_when_it_is_here_already() {
        let (index, _) = with(remote(true));
        let found = |name: &str, server| FoundServer {
            id: name.into(),
            name: name.into(),
            server,
            from: "Claude Code's settings".into(),
            project: None,
        };
        let command = McpServer::Command {
            command: "github-mcp".into(),
            args: vec![],
            secrets: vec!["TOKEN".into()],
        };
        let bare = McpServer::Command {
            command: "github-mcp".into(),
            args: vec![],
            secrets: vec![],
        };
        let all = [
            (
                DeviceId::made_at(1),
                vec![found("linear", remote(false)), found("github", command)],
            ),
            (DeviceId::made_at(2), vec![found("github", bare)]),
        ];
        let offered = to_import(&index, &all.into());
        let names: Vec<_> = offered.iter().map(|it| it.is.name.as_str()).collect();
        assert_eq!(names, ["github"]);
        assert_eq!(offered[0].about, "a command, in Claude Code's settings");
        assert_eq!(free_name(&index, "linear"), "linear-2");
    }
}
